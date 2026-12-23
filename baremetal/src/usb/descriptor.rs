//! USB descriptors (what a device says it is) and the standard requests
//! that read them and set a device up. Pure logic: the host controller
//! driver moves the bytes.

use alloc::vec::Vec;

pub const DEVICE: u8 = 1;
pub const CONFIGURATION: u8 = 2;
pub const INTERFACE: u8 = 4;
pub const ENDPOINT: u8 = 5;
pub const HID: u8 = 0x21;
pub const HID_REPORT: u8 = 0x22;
/// A UAS pipe's use, after its endpoint's descriptor.
pub const PIPE_USAGE: u8 = 0x24;
/// A SuperSpeed endpoint's bursts and streams, after its descriptor.
pub const SUPERSPEED_COMPANION: u8 = 0x30;
/// The mass storage interface class.
const MASS_STORAGE: u8 = 0x08;

/// A control request: the 8-byte setup packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub request_type: u8,
    pub request: u8,
    pub value: u16,
    pub index: u16,
    pub length: u16,
}

impl Setup {
    pub fn bytes(&self) -> [u8; 8] {
        let [v0, v1] = self.value.to_le_bytes();
        let [i0, i1] = self.index.to_le_bytes();
        let [l0, l1] = self.length.to_le_bytes();
        [self.request_type, self.request, v0, v1, i0, i1, l0, l1]
    }

    /// Whether data (if any) comes from the device.
    pub fn is_in(&self) -> bool {
        self.request_type & 0x80 != 0
    }

    /// GET_DESCRIPTOR of the device (`kind` DEVICE, CONFIGURATION...).
    pub fn get_descriptor(kind: u8, index: u8, length: u16) -> Self {
        Self { request_type: 0x80, request: 6, value: (kind as u16) << 8 | index as u16, index: 0, length }
    }

    /// GET_DESCRIPTOR addressed to an interface (a HID report descriptor).
    pub fn get_interface_descriptor(kind: u8, interface: u8, length: u16) -> Self {
        Self { request_type: 0x81, request: 6, value: (kind as u16) << 8, index: interface as u16, length }
    }

    pub fn set_configuration(value: u8) -> Self {
        Self { request_type: 0, request: 9, value: value as u16, index: 0, length: 0 }
    }

    /// CLEAR_FEATURE(ENDPOINT_HALT): the endpoint works again after a
    /// stall, its data toggle back at DATA0.
    pub fn clear_endpoint_halt(endpoint: u8) -> Self {
        Self { request_type: 0x02, request: 1, value: 0, index: endpoint as u16, length: 0 }
    }

    /// HID SET_PROTOCOL: boot (true) or report protocol.
    pub fn set_protocol(interface: u8, boot: bool) -> Self {
        Self { request_type: 0x21, request: 0x0B, value: !boot as u16, index: interface as u16, length: 0 }
    }

    /// HID SET_IDLE: report only on changes (0) or at least every
    /// `duration` x 4 ms.
    pub fn set_idle(interface: u8, duration: u8) -> Self {
        Self { request_type: 0x21, request: 0x0A, value: (duration as u16) << 8, index: interface as u16, length: 0 }
    }

    /// HID SET_REPORT of an output report (a keyboard's lights).
    pub fn set_output_report(interface: u8, length: u16) -> Self {
        Self { request_type: 0x21, request: 0x09, value: 0x0200, index: interface as u16, length }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceDescriptor {
    pub usb: u16,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub max_packet0: u8,
    pub vendor: u16,
    pub product: u16,
    pub configurations: u8,
}

impl DeviceDescriptor {
    /// From the first `bytes` of the descriptor: 8 give the class and
    /// control packet size, 18 the rest.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 8 || bytes[1] != DEVICE {
            return None;
        }
        let word = |at: usize| bytes.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        Some(Self {
            usb: word(2),
            class: bytes[4],
            subclass: bytes[5],
            protocol: bytes[6],
            max_packet0: bytes[7],
            vendor: word(8),
            product: word(10),
            configurations: bytes.get(17).copied().unwrap_or(0),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Endpoint {
    /// Bit 7: in (to the host); bits 0-3: the number.
    pub address: u8,
    /// Bits 0-1: control, isochronous, bulk, interrupt.
    pub attributes: u8,
    /// Bits 0-10 the size; bits 11-12 more transactions per microframe.
    pub max_packet: u16,
    pub interval: u8,
    /// From its SuperSpeed companion descriptor: packets it moves in a
    /// burst, less one (0-15).
    pub burst: u8,
    /// From the same: a bulk endpoint's streams, as a power of two (0:
    /// none; 4: 16 streams).
    pub streams: u8,
    /// A UAS pipe's use (its pipe usage descriptor: `uas::COMMAND_PIPE`...;
    /// 0: none said).
    pub pipe: u8,
}

pub const CONTROL: u8 = 0;
pub const ISOCHRONOUS: u8 = 1;
pub const BULK: u8 = 2;
pub const INTERRUPT: u8 = 3;

impl Endpoint {
    pub fn is_in(&self) -> bool {
        self.address & 0x80 != 0
    }

    pub fn number(&self) -> u8 {
        self.address & 0x0F
    }

    pub fn transfer_type(&self) -> u8 {
        self.attributes & 3
    }

    /// The device context index xHCI knows the endpoint by: 2 x number,
    /// plus one going in.
    pub fn dci(&self) -> u8 {
        self.number() * 2 + self.is_in() as u8
    }

    pub fn packet_size(&self) -> u16 {
        self.max_packet & 0x7FF
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub number: u8,
    pub alternate: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub endpoints: Vec<Endpoint>,
    /// From a HID descriptor: the report descriptor's length.
    pub hid_report_length: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Configuration {
    pub value: u8,
    pub interfaces: Vec<Interface>,
}

impl Configuration {
    /// The total length a configuration descriptor's first 9 bytes give.
    pub fn total_length(header: &[u8]) -> Option<u16> {
        (header.len() >= 4 && header[1] == CONFIGURATION).then(|| u16::from_le_bytes([header[2], header[3]]))
    }

    /// A whole configuration descriptor, with its interface, endpoint and
    /// class descriptors after it.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 9 || bytes[1] != CONFIGURATION {
            return None;
        }
        let total = (u16::from_le_bytes([bytes[2], bytes[3]]) as usize).min(bytes.len());
        let mut configuration = Self { value: bytes[5], interfaces: Vec::new() };
        let mut at = bytes[0] as usize;
        while at + 2 <= total {
            let length = bytes[at] as usize;
            if length < 2 || at + length > total {
                break;
            }
            let d = &bytes[at..at + length];
            match d[1] {
                INTERFACE if length >= 9 => configuration.interfaces.push(Interface {
                    number: d[2],
                    alternate: d[3],
                    class: d[5],
                    subclass: d[6],
                    protocol: d[7],
                    endpoints: Vec::new(),
                    hid_report_length: None,
                }),
                ENDPOINT if length >= 7 => {
                    if let Some(interface) = configuration.interfaces.last_mut() {
                        interface.endpoints.push(Endpoint {
                            address: d[2],
                            attributes: d[3],
                            max_packet: u16::from_le_bytes([d[4], d[5]]),
                            interval: d[6],
                            ..Endpoint::default()
                        });
                    }
                }
                // What follows an endpoint's descriptor: its SuperSpeed
                // companion, a UAS pipe's use.
                SUPERSPEED_COMPANION if length >= 6 => {
                    if let Some(endpoint) = configuration.interfaces.last_mut().and_then(|i| i.endpoints.last_mut()) {
                        endpoint.burst = d[2].min(15);
                        if endpoint.transfer_type() == BULK {
                            endpoint.streams = (d[3] & 0x1F).min(16);
                        }
                    }
                }
                // (Other classes give this type other meanings: CDC's and
                // audio's interface descriptors.)
                PIPE_USAGE if length >= 3 => {
                    if let Some(endpoint) = configuration.interfaces.last_mut().filter(|i| i.class == MASS_STORAGE).and_then(|i| i.endpoints.last_mut()) {
                        endpoint.pipe = d[2];
                    }
                }
                HID if length >= 9 => {
                    if let Some(interface) = configuration.interfaces.last_mut() {
                        // The class descriptors that follow: the report
                        // descriptor's length.
                        let count = d[5] as usize;
                        interface.hid_report_length = (0..count)
                            .map(|i| 6 + i * 3)
                            .filter(|&o| o + 3 <= length)
                            .find(|&o| d[o] == HID_REPORT)
                            .map(|o| u16::from_le_bytes([d[o + 1], d[o + 2]]));
                    }
                }
                _ => {}
            }
            at += length;
        }
        Some(configuration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// QEMU's usb-kbd: one configuration, one HID boot keyboard interface
    /// with an interrupt endpoint.
    pub const KEYBOARD_CONFIGURATION: [u8; 34] = [
        9, 2, 34, 0, 1, 1, 6, 0xA0, 50, // configuration
        9, 4, 0, 0, 1, 3, 1, 1, 7, // interface: HID, boot, keyboard
        9, 0x21, 0x11, 0x01, 0, 1, 0x22, 63, 0, // HID: report descriptor of 63 bytes
        7, 5, 0x81, 3, 8, 0, 10, // endpoint 1 in, interrupt, 8 bytes, 10 ms
    ];

    #[test]
    fn a_keyboards_configuration() {
        assert_eq!(Configuration::total_length(&KEYBOARD_CONFIGURATION[..9]), Some(34));
        let configuration = Configuration::parse(&KEYBOARD_CONFIGURATION).unwrap();
        assert_eq!(configuration.value, 1);
        assert_eq!(
            configuration.interfaces,
            vec![Interface {
                number: 0,
                alternate: 0,
                class: 3,
                subclass: 1,
                protocol: 1,
                endpoints: vec![Endpoint { address: 0x81, attributes: 3, max_packet: 8, interval: 10, ..Default::default() }],
                hid_report_length: Some(63),
            }]
        );
        let endpoint = configuration.interfaces[0].endpoints[0];
        assert!(endpoint.is_in());
        assert_eq!((endpoint.number(), endpoint.dci(), endpoint.transfer_type(), endpoint.packet_size()), (1, 3, INTERRUPT, 8));
    }

    #[test]
    fn a_superspeed_sticks_configuration() {
        // Mass storage, SCSI, bulk-only; each endpoint followed by its
        // SuperSpeed companion descriptor (type 0x30): bursts, no streams.
        let stick = [
            9, 2, 44, 0, 1, 1, 0, 0x80, 0x70, // configuration
            9, 4, 0, 0, 2, 0x08, 0x06, 0x50, 0, // interface 0
            7, 5, 0x81, 2, 0x00, 0x04, 0, // endpoint 1 in, bulk, 1024 bytes
            6, 0x30, 15, 0, 0, 0, // companion: bursts of 16
            7, 5, 0x02, 2, 0x00, 0x04, 0, // endpoint 2 out, bulk
            6, 0x30, 15, 0, 0, 0,
        ];
        let configuration = Configuration::parse(&stick).unwrap();
        let interface = &configuration.interfaces[0];
        assert_eq!((interface.class, interface.subclass, interface.protocol), (0x08, 0x06, 0x50));
        assert_eq!(interface.endpoints.iter().map(|e| (e.address, e.transfer_type(), e.packet_size(), e.dci())).collect::<Vec<_>>(), [(0x81, BULK, 1024, 3), (0x02, BULK, 1024, 4)]);
        assert!(interface.endpoints.iter().all(|e| (e.burst, e.streams, e.pipe) == (15, 0, 0)));
    }

    #[test]
    fn a_uas_disks_pipes_bursts_and_streams() {
        // A UAS-only disk case at SuperSpeed: four bulk endpoints, each
        // with its companion (streams on all but the command pipe) and its
        // pipe usage descriptor (type 0x24).
        let case = [
            9, 2, 86, 0, 1, 1, 0, 0x80, 0x70, // configuration
            9, 4, 0, 0, 4, 0x08, 0x06, 0x62, 0, // interface 0: SCSI over UAS
            7, 5, 0x01, 2, 0x00, 0x04, 0, // endpoint 1 out
            6, 0x30, 0, 0, 0, 0, // no burst, no streams
            4, 0x24, 1, 0, // command pipe
            7, 5, 0x82, 2, 0x00, 0x04, 0, // endpoint 2 in
            6, 0x30, 0, 5, 0, 0, // 32 streams
            4, 0x24, 2, 0, // status pipe
            7, 5, 0x83, 2, 0x00, 0x04, 0,
            6, 0x30, 15, 5, 0, 0, // bursts of 16, 32 streams
            4, 0x24, 3, 0, // data in
            7, 5, 0x04, 2, 0x00, 0x04, 0,
            6, 0x30, 15, 5, 0, 0,
            4, 0x24, 4, 0, // data out
        ];
        let configuration = Configuration::parse(&case).unwrap();
        let endpoints: Vec<(u8, u8, u8, u8)> = configuration.interfaces[0].endpoints.iter().map(|e| (e.address, e.burst, e.streams, e.pipe)).collect();
        assert_eq!(endpoints, [(0x01, 0, 0, 1), (0x82, 0, 5, 2), (0x83, 15, 5, 3), (0x04, 15, 5, 4)]);
        // Another class's 0x24 (a CDC functional descriptor) is not a pipe.
        let mut other = case;
        other[14] = 0x02;
        assert!(Configuration::parse(&other).unwrap().interfaces[0].endpoints.iter().all(|e| e.pipe == 0));
    }

    #[test]
    fn clearing_an_endpoints_halt_names_the_endpoint() {
        assert_eq!(Setup::clear_endpoint_halt(0x81).bytes(), [0x02, 1, 0, 0, 0x81, 0, 0, 0]);
    }

    #[test]
    fn a_truncated_or_odd_configuration_keeps_what_is_whole() {
        // Cut in the middle of the endpoint descriptor.
        let configuration = Configuration::parse(&KEYBOARD_CONFIGURATION[..30]).unwrap();
        assert_eq!(configuration.interfaces.len(), 1);
        assert!(configuration.interfaces[0].endpoints.is_empty());
        // A descriptor of length 0 ends the walk rather than looping.
        let mut odd = KEYBOARD_CONFIGURATION;
        odd[18] = 0;
        let configuration = Configuration::parse(&odd).unwrap();
        assert_eq!(configuration.interfaces[0].hid_report_length, None);
        assert!(Configuration::parse(&[9, 4, 0, 0, 0, 0, 0, 0, 0]).is_none());
        // An endpoint before any interface is ignored.
        let lone = [9, 2, 16, 0, 0, 1, 0, 0, 0, 7, 5, 0x81, 3, 8, 0, 10];
        assert!(Configuration::parse(&lone).unwrap().interfaces.is_empty());
    }

    #[test]
    fn device_descriptors() {
        let first8 = [18, 1, 0x00, 0x02, 0, 0, 0, 64];
        let d = DeviceDescriptor::parse(&first8).unwrap();
        assert_eq!((d.usb, d.max_packet0, d.vendor), (0x200, 64, 0));
        let full = [18, 1, 0x00, 0x02, 0, 0, 0, 8, 0x27, 0x06, 0x01, 0x00, 0, 0, 1, 4, 0xB, 1];
        let d = DeviceDescriptor::parse(&full).unwrap();
        assert_eq!((d.vendor, d.product, d.max_packet0, d.configurations), (0x0627, 1, 8, 1));
        assert!(DeviceDescriptor::parse(&[18, 2, 0, 0, 0, 0, 0, 0]).is_none());
        assert!(DeviceDescriptor::parse(&[18, 1]).is_none());
    }

    #[test]
    fn setup_packets() {
        assert_eq!(Setup::get_descriptor(DEVICE, 0, 18).bytes(), [0x80, 6, 0, 1, 0, 0, 18, 0]);
        assert_eq!(Setup::get_descriptor(CONFIGURATION, 0, 9).bytes(), [0x80, 6, 0, 2, 0, 0, 9, 0]);
        assert_eq!(Setup::get_interface_descriptor(HID_REPORT, 1, 0x50).bytes(), [0x81, 6, 0, 0x22, 1, 0, 0x50, 0]);
        assert_eq!(Setup::set_configuration(1).bytes(), [0, 9, 1, 0, 0, 0, 0, 0]);
        assert_eq!(Setup::set_protocol(0, true).bytes(), [0x21, 0x0B, 0, 0, 0, 0, 0, 0]);
        assert_eq!(Setup::set_protocol(2, false).bytes(), [0x21, 0x0B, 1, 0, 2, 0, 0, 0]);
        assert_eq!(Setup::set_idle(0, 0).bytes(), [0x21, 0x0A, 0, 0, 0, 0, 0, 0]);
        assert_eq!(Setup::set_output_report(0, 1).bytes(), [0x21, 9, 0, 2, 0, 0, 1, 0]);
        assert!(Setup::get_descriptor(DEVICE, 0, 8).is_in());
        assert!(!Setup::set_configuration(1).is_in());
    }
}
