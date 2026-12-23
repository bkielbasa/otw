//! What xHCI's data structures and registers hold, bit by bit: slot and
//! endpoint contexts, port status words, the extended capability list.
//! Pure logic, no hardware.

// Port speeds, as PORTSC and slot contexts give them.
pub const FULL_SPEED: u8 = 1;
pub const LOW_SPEED: u8 = 2;
pub const HIGH_SPEED: u8 = 3;
pub const SUPER_SPEED: u8 = 4;

pub fn speed_name(speed: u8) -> &'static str {
    match speed {
        FULL_SPEED => "full speed",
        LOW_SPEED => "low speed",
        HIGH_SPEED => "high speed",
        SUPER_SPEED => "SuperSpeed",
        5 => "SuperSpeedPlus",
        _ => "unknown speed",
    }
}

/// The control endpoint's packet size before the device says (its device
/// descriptor's first 8 bytes then tell).
pub fn default_max_packet0(speed: u8) -> u16 {
    match speed {
        LOW_SPEED | FULL_SPEED => 8,
        HIGH_SPEED => 64,
        _ => 512,
    }
}

/// An endpoint context's interval (2^n x 125 us) from an interrupt
/// endpoint descriptor's bInterval: milliseconds at low and full speed,
/// 2^(b-1) microframes above.
pub fn interrupt_interval(speed: u8, b_interval: u8) -> u8 {
    match speed {
        LOW_SPEED | FULL_SPEED => {
            let frames = (b_interval.max(1) as u32) * 8;
            (31 - frames.leading_zeros()).clamp(3, 10) as u8
        }
        _ => b_interval.clamp(1, 16) - 1,
    }
}

// Endpoint types in an endpoint context.
pub const EP_CONTROL: u8 = 4;
pub const EP_BULK_OUT: u8 = 2;
pub const EP_BULK_IN: u8 = 6;
pub const EP_INTERRUPT_OUT: u8 = 3;
pub const EP_INTERRUPT_IN: u8 = 7;

/// A slot context: where the device is (its root hub port, and the hub
/// ports on the way: the route string), its speed, how many endpoint
/// contexts are valid; for a hub, its ports; for a low or full speed
/// device behind a high speed hub, the hub that translates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    pub speed: u8,
    pub root_port: u8,
    /// A hub port number (1-15) every 4 bits, the first hub's lowest.
    pub route: u32,
    pub context_entries: u8,
    /// A hub: its ports, its transaction translator's think time (0-3),
    /// one translator per port.
    pub hub: Option<(u8, u8, bool)>,
    /// The high speed hub (slot, port) translating for this low or full
    /// speed device.
    pub tt: Option<(u8, u8)>,
}

impl Slot {
    pub fn words(&self) -> [u32; 8] {
        let mut c = [0u32; 8];
        c[0] = (self.route & 0xF_FFFF) | (self.speed as u32) << 20 | (self.context_entries as u32) << 27;
        c[1] = (self.root_port as u32) << 16;
        if let Some((ports, think_time, multiple)) = self.hub {
            c[0] |= 1 << 26 | (multiple as u32) << 25;
            c[1] |= (ports as u32) << 24;
            c[2] |= ((think_time & 3) as u32) << 16;
        }
        if let Some((slot, port)) = self.tt {
            c[2] |= slot as u32 | (port as u32) << 8;
        }
        c
    }
}

/// The route string of a device on `port` of a hub at `depth` (0: on a
/// root port) with route `route`; none past 5 hubs or port 15 (the
/// string's limits).
pub fn child_route(route: u32, depth: u8, port: u8) -> Option<u32> {
    (depth < 5 && (1..=15).contains(&port)).then(|| route | (port as u32) << (4 * depth))
}

/// How a device's place is written in the log: its root port, then the
/// hub ports on the way ("5.3").
pub fn location_name(root_port: u8, route: u32) -> alloc::string::String {
    let mut name = alloc::format!("{root_port}");
    let mut route = route;
    while route & 0xF != 0 {
        name.push_str(&alloc::format!(".{}", route & 0xF));
        route >>= 4;
    }
    name
}

/// The transaction translator of a device of `speed` on `port` of the hub
/// in `hub_slot` (of `hub_speed`, itself translated by `hub_tt`): low and
/// full speed devices need the nearest high speed hub's.
pub fn child_tt(speed: u8, hub_slot: u8, hub_speed: u8, port: u8, hub_tt: Option<(u8, u8)>) -> Option<(u8, u8)> {
    if !matches!(speed, LOW_SPEED | FULL_SPEED) {
        return None;
    }
    if hub_speed == HIGH_SPEED {
        Some((hub_slot, port))
    } else {
        hub_tt
    }
}

/// An endpoint context (8 dwords).
pub struct EndpointContext {
    pub kind: u8,
    pub max_packet: u16,
    pub max_burst: u8,
    pub interval: u8,
    /// The transfer ring, with its cycle bit in bit 0.
    pub dequeue: u64,
    pub average_trb_length: u16,
    pub max_esit_payload: u32,
    /// A bulk endpoint's streams (MaxPStreams: an array of 2^(n+1) stream
    /// contexts, linear, `dequeue` its address; 0: one ring, no streams).
    pub max_streams: u8,
}

impl EndpointContext {
    pub fn words(&self) -> [u32; 8] {
        let mut c = [0u32; 8];
        let streams = if self.max_streams > 0 { (self.max_streams as u32 & 0x1F) << 10 | 1 << 15 } else { 0 };
        c[0] = streams | (self.interval as u32) << 16 | (self.max_esit_payload >> 16) << 24;
        // Three tries on errors; isochronous endpoints get none.
        let errors = if matches!(self.kind, 1 | 5) { 0 } else { 3 };
        c[1] = errors << 1 | (self.kind as u32) << 3 | (self.max_burst as u32) << 8 | (self.max_packet as u32) << 16;
        c[2] = self.dequeue as u32;
        c[3] = (self.dequeue >> 32) as u32;
        c[4] = self.average_trb_length as u32 | (self.max_esit_payload & 0xFFFF) << 16;
        c
    }
}

/// Streams a stream context array of `max_streams` (MaxPStreams) has: 2^(n+1)
/// entries, the first not a stream.
pub fn stream_array_entries(max_streams: u8) -> usize {
    2 << max_streams
}

/// One entry of a stream context array: the stream's ring (its cycle bit
/// in bit 0), a primary transfer ring.
pub fn stream_context(dequeue: u64) -> [u32; 4] {
    const PRIMARY_RING: u32 = 1 << 1;
    [(dequeue as u32 & !0xE) | PRIMARY_RING, (dequeue >> 32) as u32, 0, 0]
}

/// The control endpoint's context.
pub fn control_endpoint(max_packet: u16, dequeue: u64) -> [u32; 8] {
    EndpointContext { kind: EP_CONTROL, max_packet, max_burst: 0, interval: 0, dequeue, average_trb_length: 8, max_esit_payload: 0, max_streams: 0 }.words()
}

// ── PORTSC ──

pub const PORT_CONNECTED: u32 = 1 << 0;
pub const PORT_ENABLED: u32 = 1 << 1;
pub const PORT_RESET: u32 = 1 << 4;
pub const PORT_POWER: u32 = 1 << 9;
pub const PORT_CONNECT_CHANGE: u32 = 1 << 17;
pub const PORT_RESET_CHANGE: u32 = 1 << 21;
/// The change bits (cleared by writing ones).
pub const PORT_CHANGES: u32 = 0x00FE_0000;
/// Bits that keep their value only if written back (power, indicator,
/// wake settings). Everything else either acts when written as one
/// (enabled: disables; the change bits: clear) or is read-only.
const PORT_PRESERVE: u32 = PORT_POWER | 3 << 14 | 7 << 25;

pub fn port_speed(portsc: u32) -> u8 {
    ((portsc >> 10) & 0xF) as u8
}

/// The value to write to a port's status register to set `bits` (reset,
/// power, change bits to clear) without changing anything else.
pub fn port_write(portsc: u32, bits: u32) -> u32 {
    portsc & PORT_PRESERVE | bits
}

// ── Extended capabilities ──

pub const CAP_LEGACY: u8 = 1;
pub const CAP_PROTOCOL: u8 = 2;

/// The extended capabilities (id, dword offset from the registers' start)
/// from the first at `first` (HCCPARAMS1 bits 16-31, in dwords), reading
/// dwords with `read`.
pub fn capabilities(first: u32, read: impl Fn(u32) -> u32) -> alloc::vec::Vec<(u8, u32)> {
    let mut list = alloc::vec::Vec::new();
    let mut at = first;
    while at != 0 && list.len() < 64 {
        let word = read(at);
        list.push((word as u8, at));
        let next = (word >> 8) & 0xFF;
        if next == 0 {
            break;
        }
        at += next;
    }
    list
}

/// A Supported Protocol capability (its first three dwords): the USB major
/// version of its ports, and the ports (first, count; ports count from 1).
pub fn supported_protocol(words: [u32; 3]) -> Option<(u8, u8, u8)> {
    // "USB " in the name dword.
    if words[0] as u8 != CAP_PROTOCOL || words[1] != 0x2042_5355 {
        return None;
    }
    Some(((words[0] >> 24) as u8, words[2] as u8, (words[2] >> 8) as u8))
}

// The legacy support capability: who owns the controller.
pub const BIOS_OWNED: u32 = 1 << 16;
pub const OS_OWNED: u32 = 1 << 24;

/// The legacy control word with the firmware's SMIs off and their events
/// cleared.
pub fn legacy_control_without_smi(value: u32) -> u32 {
    // Keep the reserved bits; clear the enables (0, 4, 13-16); write ones
    // to the event bits (29-31).
    (value & (0x7 << 1 | 0xFF << 5 | 0x7 << 17)) | 0x7 << 29
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals() {
        // Full speed, 10 ms: 80 frames' worth of microframes -> 2^6.
        assert_eq!(interrupt_interval(FULL_SPEED, 10), 6);
        assert_eq!(interrupt_interval(LOW_SPEED, 1), 3);
        assert_eq!(interrupt_interval(FULL_SPEED, 0), 3);
        assert_eq!(interrupt_interval(FULL_SPEED, 255), 10);
        // High speed: 2^(bInterval - 1) microframes.
        assert_eq!(interrupt_interval(HIGH_SPEED, 4), 3);
        assert_eq!(interrupt_interval(HIGH_SPEED, 0), 0);
        assert_eq!(interrupt_interval(SUPER_SPEED, 20), 15);
    }

    #[test]
    fn contexts() {
        let slot = Slot { speed: FULL_SPEED, root_port: 3, context_entries: 1, ..Slot::default() }.words();
        assert_eq!(slot[0], 1 << 20 | 1 << 27);
        assert_eq!(slot[1], 3 << 16);
        assert_eq!(slot[2], 0);
        let ep0 = control_endpoint(8, 0x1_2345_6001);
        assert_eq!(ep0[1], 3 << 1 | 4 << 3 | 8 << 16);
        assert_eq!((ep0[2], ep0[3], ep0[4]), (0x2345_6001, 1, 8));
        let interrupt = EndpointContext {
            kind: EP_INTERRUPT_IN,
            max_packet: 8,
            max_burst: 0,
            interval: 6,
            dequeue: 0x5001,
            average_trb_length: 8,
            max_esit_payload: 0x1_0008,
            max_streams: 0,
        }
        .words();
        assert_eq!(interrupt[0], 6 << 16 | 1 << 24);
        assert_eq!(interrupt[1], 3 << 1 | 7 << 3 | 8 << 16);
        assert_eq!(interrupt[4], 8 | 8 << 16);
        // A bulk endpoint with streams: MaxPStreams and LSA in the first
        // word, the burst in the second, the stream array's address.
        let streams = EndpointContext {
            kind: EP_BULK_IN,
            max_packet: 1024,
            max_burst: 15,
            interval: 0,
            dequeue: 0x7000,
            average_trb_length: 3072,
            max_esit_payload: 0,
            max_streams: 1,
        }
        .words();
        assert_eq!(streams[0], 1 << 10 | 1 << 15);
        assert_eq!(streams[1], 3 << 1 | 6 << 3 | 15 << 8 | 1024 << 16);
        assert_eq!((streams[2], streams[3]), (0x7000, 0));
        assert_eq!(stream_array_entries(1), 4);
        assert_eq!(stream_context(0x1_2345_6001), [0x2345_6003, 1, 0, 0]);
        assert_eq!(stream_context(0x8000), [0x8002, 0, 0, 0]);
        assert_eq!(default_max_packet0(HIGH_SPEED), 64);
        assert_eq!(default_max_packet0(SUPER_SPEED), 512);
        assert_eq!(default_max_packet0(LOW_SPEED), 8);
    }

    #[test]
    fn devices_behind_hubs() {
        // A high speed hub with 4 ports on root port 2, think time 1.
        let hub = Slot { speed: HIGH_SPEED, root_port: 2, context_entries: 3, hub: Some((4, 1, false)), ..Slot::default() }.words();
        assert_eq!(hub[0], 3 << 20 | 3 << 27 | 1 << 26);
        assert_eq!(hub[1], 2 << 16 | 4 << 24);
        assert_eq!(hub[2], 1 << 16);
        // A keyboard on its port 3: route 3, translated by the hub (slot 5).
        let route = child_route(0, 0, 3).unwrap();
        let tt = child_tt(FULL_SPEED, 5, HIGH_SPEED, 3, None);
        assert_eq!((route, tt), (3, Some((5, 3))));
        let keyboard = Slot { speed: FULL_SPEED, root_port: 2, route, context_entries: 1, tt, ..Slot::default() }.words();
        assert_eq!(keyboard[0], 3 | 1 << 20 | 1 << 27);
        assert_eq!(keyboard[2], 5 | 3 << 8);
        // A second hub on port 1 of that one, a mouse on its port 7: the
        // first hub still translates.
        let route = child_route(child_route(0, 0, 1).unwrap(), 1, 7).unwrap();
        assert_eq!(route, 0x71);
        let full_hub_tt = child_tt(FULL_SPEED, 5, HIGH_SPEED, 1, None);
        assert_eq!(child_tt(LOW_SPEED, 6, FULL_SPEED, 7, full_hub_tt), Some((5, 1)));
        // High speed devices behind high speed hubs need none.
        assert_eq!(child_tt(HIGH_SPEED, 5, HIGH_SPEED, 2, None), None);
        // A full speed device behind a full speed hub on a root port: none
        // either (the root port talks full speed).
        assert_eq!(child_tt(FULL_SPEED, 5, FULL_SPEED, 2, None), None);
        // The route string's limits.
        assert_eq!(child_route(0, 0, 16), None);
        assert_eq!(child_route(0, 0, 0), None);
        assert_eq!(child_route(0x11111, 5, 1), None);
        assert_eq!(child_route(0x1111, 4, 2), Some(0x21111));
        assert_eq!(location_name(5, 0), "5");
        assert_eq!(location_name(5, 0x71), "5.1.7");
    }

    #[test]
    fn port_writes_keep_power_and_never_disable() {
        let portsc = PORT_CONNECTED | PORT_ENABLED | PORT_POWER | 3 << 10 | PORT_CONNECT_CHANGE | PORT_RESET_CHANGE;
        assert_eq!(port_speed(portsc), 3);
        // Resetting: power stays, enabled (write one: disables) and the
        // change bits (write one: clears) are not written.
        assert_eq!(port_write(portsc, PORT_RESET), PORT_POWER | PORT_RESET);
        // Clearing what changed.
        assert_eq!(port_write(portsc, portsc & PORT_CHANGES), PORT_POWER | PORT_CONNECT_CHANGE | PORT_RESET_CHANGE);
    }

    #[test]
    fn walking_the_capability_list() {
        // At dword 0x100: legacy, next 4 on; then protocol, next 8 on;
        // then protocol, the last.
        let read = |at: u32| match at {
            0x100 => 0x0000_0401,
            0x104 => 0x0300_0802,
            0x10C => 0x0200_0002,
            _ => 0,
        };
        assert_eq!(capabilities(0x100, read), [(CAP_LEGACY, 0x100), (CAP_PROTOCOL, 0x104), (CAP_PROTOCOL, 0x10C)]);
        assert!(capabilities(0, read).is_empty());
        // A loop in a broken list ends.
        assert_eq!(capabilities(1, |_| 0x0000_0101).len(), 64);
    }

    #[test]
    fn supported_protocols() {
        assert_eq!(supported_protocol([0x0200_0002, 0x2042_5355, 0x0000_0401]), Some((2, 1, 4)));
        assert_eq!(supported_protocol([0x0300_0002, 0x2042_5355, 0x0000_0405]), Some((3, 5, 4)));
        assert_eq!(supported_protocol([0x0300_0002, 0, 0]), None);
    }

    #[test]
    fn handing_over_from_the_firmware_turns_its_smis_off() {
        let value = legacy_control_without_smi(0xE001_E011);
        assert_eq!(value & (1 | 1 << 4 | 0xF << 13), 0);
        assert_eq!(value >> 29, 7);
    }
}
