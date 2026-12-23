//! USB hubs (class driver): hub chips on boards and in laptops, monitors',
//! keyboards' and docks' hubs. The hub's ports are powered, watched (its
//! status change endpoint says which port changed), and a device that
//! comes is reset and handed to the core (`Control::child_attached`),
//! which sets it up as it does devices on the controller's own ports.
//! USB 2 hubs and SuperSpeed hubs (the USB 3 half of a USB 3 hub). Pure
//! logic but for the requests, which tests pretend.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use super::class::{Control, Function, InputEvent, UsbError};
use super::context;
use super::descriptor::{self, DeviceDescriptor, Endpoint, Interface, Setup};

pub const CLASS_HUB: u8 = 9;
const HUB_DESCRIPTOR: u8 = 0x29;
const SUPERSPEED_HUB_DESCRIPTOR: u8 = 0x2A;

// Port features.
const PORT_RESET: u16 = 4;
const PORT_POWER: u16 = 8;
const C_PORT_CONNECTION: u16 = 16;
const C_PORT_RESET: u16 = 20;
const C_BH_PORT_RESET: u16 = 29;

// Port status bits.
const CONNECTED: u16 = 1 << 0;
const ENABLED: u16 = 1 << 1;
const LOW_SPEED: u16 = 1 << 9;
const HIGH_SPEED: u16 = 1 << 10;
// Port change bits.
const CONNECTION_CHANGED: u16 = 1 << 0;
const RESET_DONE: u16 = 1 << 4;
const BH_RESET_DONE: u16 = 1 << 5;

/// The route string has room for ports 1-15.
pub const MAX_PORTS: u8 = 15;

pub fn get_hub_descriptor(superspeed: bool, length: u16) -> Setup {
    let kind = if superspeed { SUPERSPEED_HUB_DESCRIPTOR } else { HUB_DESCRIPTOR };
    Setup { request_type: 0xA0, request: 6, value: (kind as u16) << 8, index: 0, length }
}

pub fn get_hub_status() -> Setup {
    Setup { request_type: 0xA0, request: 0, value: 0, index: 0, length: 4 }
}

pub fn clear_hub_feature(feature: u16) -> Setup {
    Setup { request_type: 0x20, request: 1, value: feature, index: 0, length: 0 }
}

/// A SuperSpeed hub is told how deep it is (it routes by that).
pub fn set_hub_depth(depth: u8) -> Setup {
    Setup { request_type: 0x20, request: 12, value: depth as u16, index: 0, length: 0 }
}

pub fn get_port_status(port: u8) -> Setup {
    Setup { request_type: 0xA3, request: 0, value: 0, index: port as u16, length: 4 }
}

pub fn set_port_feature(feature: u16, port: u8) -> Setup {
    Setup { request_type: 0x23, request: 3, value: feature, index: port as u16, length: 0 }
}

pub fn clear_port_feature(feature: u16, port: u8) -> Setup {
    Setup { request_type: 0x23, request: 1, value: feature, index: port as u16, length: 0 }
}

/// What a hub descriptor says: ports, the transaction translator's think
/// time (0-3), the time ports take to power up (ms).
pub fn parse_hub_descriptor(bytes: &[u8]) -> Option<(u8, u8, u32)> {
    if bytes.len() < 7 || !matches!(bytes[1], HUB_DESCRIPTOR | SUPERSPEED_HUB_DESCRIPTOR) {
        return None;
    }
    let characteristics = u16::from_le_bytes([bytes[3], bytes[4]]);
    Some((bytes[2], ((characteristics >> 5) & 3) as u8, bytes[5] as u32 * 2))
}

/// The features that clear a port's change bits.
pub fn change_features(change: u16, superspeed: bool) -> Vec<u16> {
    // Bit n of the changes is cleared by feature 16 + n (connection,
    // enable, suspend, over-current, reset); SuperSpeed hubs have no
    // enable or suspend changes but warm reset, link state and config
    // error ones.
    let bits: &[(u16, u16)] = if superspeed {
        &[(0, C_PORT_CONNECTION), (3, 19), (4, C_PORT_RESET), (5, C_BH_PORT_RESET), (6, 25), (7, 26)]
    } else {
        &[(0, C_PORT_CONNECTION), (1, 17), (2, 18), (3, 19), (4, C_PORT_RESET)]
    };
    bits.iter().filter(|(bit, _)| change & 1 << bit != 0).map(|&(_, feature)| feature).collect()
}

/// The xHCI speed of a device on a port with this status.
pub fn port_speed(status: u16, superspeed: bool) -> u8 {
    if superspeed {
        context::SUPER_SPEED
    } else if status & LOW_SPEED != 0 {
        context::LOW_SPEED
    } else if status & HIGH_SPEED != 0 {
        context::HIGH_SPEED
    } else {
        context::FULL_SPEED
    }
}

pub fn probe(_device: &DeviceDescriptor, interface: &Interface) -> Option<Box<dyn Function>> {
    if interface.class != CLASS_HUB || interface.alternate != 0 {
        return None;
    }
    let endpoint = *interface.endpoints.iter().find(|e| e.is_in() && e.transfer_type() == descriptor::INTERRUPT)?;
    Some(Box::new(Hub { endpoint, ports: 0, superspeed: false, changed: 0, connected: 0 }))
}

pub struct Hub {
    endpoint: Endpoint,
    ports: u8,
    superspeed: bool,
    /// Ports to look at (bit n: port n; bit 0 the hub itself).
    changed: u32,
    /// Ports with a device handed to the core.
    connected: u32,
}

impl Hub {
    fn status(control: &mut dyn Control, setup: Setup) -> Result<(u16, u16), UsbError> {
        let mut bytes = [0u8; 4];
        if control.control_in(setup, &mut bytes)? < 4 {
            return Err(UsbError::Unsupported);
        }
        Ok((u16::from_le_bytes([bytes[0], bytes[1]]), u16::from_le_bytes([bytes[2], bytes[3]])))
    }

    /// A port changed (or is looked at the first time).
    fn check_port(&mut self, control: &mut dyn Control, port: u8) -> Result<(), UsbError> {
        let (status, change) = Self::status(control, get_port_status(port))?;
        for feature in change_features(change, self.superspeed) {
            control.control_out(clear_port_feature(feature, port), &[])?;
        }
        let bit = 1u32 << port;
        let connected = status & CONNECTED != 0;
        if self.connected & bit != 0 && (!connected || change & CONNECTION_CHANGED != 0) {
            self.connected &= !bit;
            control.child_detached(port);
        }
        if !connected || self.connected & bit != 0 {
            return Ok(());
        }
        // Let the plug settle, then reset the port: that enables it, and
        // tells the device's speed.
        control.sleep_ms(100);
        control.control_out(set_port_feature(PORT_RESET, port), &[])?;
        let mut status = 0;
        let mut done = false;
        for _ in 0..50 {
            control.sleep_ms(10);
            let (now, change) = Self::status(control, get_port_status(port))?;
            status = now;
            if change & (RESET_DONE | BH_RESET_DONE) != 0 {
                for feature in change_features(change & (RESET_DONE | BH_RESET_DONE), self.superspeed) {
                    control.control_out(clear_port_feature(feature, port), &[])?;
                }
                done = true;
                break;
            }
        }
        if !done || status & ENABLED == 0 || status & CONNECTED == 0 {
            return Err(UsbError::Timeout);
        }
        // The device's time to recover from the reset.
        control.sleep_ms(10);
        self.connected |= bit;
        control.child_attached(port, port_speed(status, self.superspeed));
        Ok(())
    }
}

impl Function for Hub {
    fn name(&self) -> &'static str {
        "hub"
    }

    fn endpoints(&self) -> Vec<Endpoint> {
        vec![self.endpoint]
    }

    fn start(&mut self, control: &mut dyn Control) -> Result<(), UsbError> {
        self.superspeed = control.speed() >= context::SUPER_SPEED;
        if self.superspeed {
            control.control_out(set_hub_depth(control.depth()), &[])?;
        }
        let mut bytes = [0u8; 16];
        let n = control.control_in(get_hub_descriptor(self.superspeed, bytes.len() as u16), &mut bytes)?;
        let (ports, think_time, power_ms) = parse_hub_descriptor(&bytes[..n]).ok_or(UsbError::Unsupported)?;
        self.ports = ports.min(MAX_PORTS);
        control.set_hub(self.ports, think_time)?;
        for port in 1..=self.ports {
            control.control_out(set_port_feature(PORT_POWER, port), &[])?;
        }
        control.sleep_ms(power_ms.max(20));
        // Every port once: what is plugged in already.
        self.changed = (1u32 << (self.ports + 1)) - 2;
        Ok(())
    }

    fn report(&mut self, _endpoint: u8, data: &[u8], _now_us: u64, _input: &mut Vec<InputEvent>) {
        for bit in 0..=self.ports as usize {
            if data.get(bit / 8).is_some_and(|b| b & 1 << (bit % 8) != 0) {
                self.changed |= 1 << bit;
            }
        }
    }

    fn tick(&mut self, control: &mut dyn Control, _now_us: u64, _input: &mut Vec<InputEvent>) {
        let changed = core::mem::take(&mut self.changed);
        if changed & 1 != 0 {
            // The hub's own changes (power, over-current): acknowledged.
            if let Ok((_, change)) = Self::status(control, get_hub_status()) {
                for feature in [0u16, 1].into_iter().filter(|f| change & 1 << f != 0) {
                    let _ = control.control_out(clear_hub_feature(feature), &[]);
                }
            }
        }
        for port in (1..=self.ports).filter(|p| changed & 1 << p != 0) {
            let _ = self.check_port(control, port);
        }
    }

    fn removed(&mut self, _input: &mut Vec<InputEvent>) {
        // The core takes the devices on its ports away with it.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// A hub with 4 ports: what is plugged in where, and what it was asked.
    struct PretendHub {
        superspeed: bool,
        /// (status, change) of each port (index port - 1).
        ports: [(u16, u16); 4],
        /// A device to show on each port when it is reset: its status bits.
        speed_bits: [u16; 4],
        sent: Vec<Setup>,
        hub: Option<(u8, u8)>,
        attached: Vec<(u8, u8)>,
        detached: Vec<u8>,
        slept: u32,
    }

    impl PretendHub {
        fn new() -> Self {
            Self {
                superspeed: false,
                ports: [(0x100, 0); 4],
                speed_bits: [0; 4],
                sent: Vec::new(),
                hub: None,
                attached: Vec::new(),
                detached: Vec::new(),
                slept: 0,
            }
        }

        fn plug(&mut self, port: usize, speed_bits: u16) {
            self.ports[port - 1] = (0x100 | CONNECTED, CONNECTION_CHANGED);
            self.speed_bits[port - 1] = speed_bits;
        }

        fn unplug(&mut self, port: usize) {
            self.ports[port - 1] = (0x100, CONNECTION_CHANGED);
        }
    }

    impl Control for PretendHub {
        fn control_in(&mut self, setup: Setup, buffer: &mut [u8]) -> Result<usize, UsbError> {
            self.sent.push(setup);
            let data: Vec<u8> = match (setup.request_type, setup.request) {
                (0xA0, 6) => vec![9, (setup.value >> 8) as u8, 4, 0x20, 0, 50, 0, 0, 0xFF],
                (0xA3, 0) => {
                    let (status, change) = self.ports[setup.index as usize - 1];
                    [status.to_le_bytes(), change.to_le_bytes()].concat()
                }
                (0xA0, 0) => vec![0, 0, 0, 0],
                _ => return Err(UsbError::Stall),
            };
            let n = data.len().min(buffer.len());
            buffer[..n].copy_from_slice(&data[..n]);
            Ok(n)
        }

        fn control_out(&mut self, setup: Setup, _data: &[u8]) -> Result<(), UsbError> {
            self.sent.push(setup);
            if setup.request_type == 0x23 {
                let port = setup.index as usize - 1;
                match (setup.request, setup.value) {
                    // A reset: enabled, with the device's speed.
                    (3, PORT_RESET) => {
                        let (status, change) = self.ports[port];
                        self.ports[port] = (status | ENABLED | self.speed_bits[port], change | RESET_DONE);
                    }
                    (1, feature) if feature >= 16 => {
                        let bit = match feature {
                            29 => 5,
                            25 => 6,
                            26 => 7,
                            f => f - 16,
                        };
                        self.ports[port].1 &= !(1 << bit);
                    }
                    _ => {}
                }
            }
            Ok(())
        }

        fn sleep_ms(&mut self, ms: u32) {
            self.slept += ms;
        }

        fn speed(&self) -> u8 {
            if self.superspeed {
                context::SUPER_SPEED
            } else {
                context::HIGH_SPEED
            }
        }

        fn depth(&self) -> u8 {
            1
        }

        fn set_hub(&mut self, ports: u8, think_time: u8) -> Result<(), UsbError> {
            self.hub = Some((ports, think_time));
            Ok(())
        }

        fn child_attached(&mut self, port: u8, speed: u8) {
            self.attached.push((port, speed));
        }

        fn child_detached(&mut self, port: u8) {
            self.detached.push(port);
        }
    }

    fn hub_interface() -> Interface {
        Interface {
            number: 0,
            alternate: 0,
            class: CLASS_HUB,
            subclass: 0,
            protocol: 1,
            endpoints: vec![Endpoint { address: 0x81, attributes: 3, max_packet: 1, interval: 12, ..Default::default() }],
            hid_report_length: None,
        }
    }

    fn device() -> DeviceDescriptor {
        DeviceDescriptor::parse(&[18, 1, 0, 2, 9, 0, 1, 64]).unwrap()
    }

    #[test]
    fn a_hub_powers_its_ports_and_finds_what_is_plugged_in() {
        let mut hub = probe(&device(), &hub_interface()).unwrap();
        assert_eq!(hub.name(), "hub");
        let mut bus = PretendHub::new();
        bus.plug(2, LOW_SPEED);
        bus.plug(4, HIGH_SPEED);
        hub.start(&mut bus).unwrap();
        assert_eq!(bus.sent[0], get_hub_descriptor(false, 16));
        assert_eq!(bus.hub, Some((4, 1)), "4 ports, think time 1 (characteristics 0x20)");
        for port in 1..=4 {
            assert!(bus.sent.contains(&set_port_feature(PORT_POWER, port)));
        }
        assert!(bus.slept >= 100, "the descriptor's power-on time (2 x 50 ms)");
        assert!(bus.attached.is_empty(), "nothing set up before the first tick");
        let mut input = Vec::new();
        hub.tick(&mut bus, 0, &mut input);
        assert_eq!(bus.attached, [(2, context::LOW_SPEED), (4, context::HIGH_SPEED)]);
        assert!(bus.sent.contains(&set_port_feature(PORT_RESET, 2)));
        assert!(!bus.sent.contains(&set_port_feature(PORT_RESET, 1)), "empty ports are left alone");
        // The changes are acknowledged.
        assert!(bus.sent.contains(&clear_port_feature(C_PORT_CONNECTION, 2)));
        assert!(bus.sent.contains(&clear_port_feature(C_PORT_RESET, 4)));
        assert_eq!(bus.ports[1].1, 0);
        // Nothing changed: nothing asked.
        let count = bus.sent.len();
        hub.tick(&mut bus, 0, &mut input);
        assert_eq!(bus.sent.len(), count);
    }

    #[test]
    fn the_status_change_endpoint_says_which_ports_to_look_at() {
        let mut hub = probe(&device(), &hub_interface()).unwrap();
        let mut bus = PretendHub::new();
        hub.start(&mut bus).unwrap();
        let mut input = Vec::new();
        hub.tick(&mut bus, 0, &mut input);
        // Plugged into port 3 later: the hub says so (bit 3).
        bus.plug(3, 0);
        hub.report(0x81, &[1 << 3], 0, &mut input);
        hub.tick(&mut bus, 0, &mut input);
        assert_eq!(bus.attached, [(3, context::FULL_SPEED)]);
        // Unplugged.
        bus.unplug(3);
        hub.report(0x81, &[1 << 3], 0, &mut input);
        hub.tick(&mut bus, 0, &mut input);
        assert_eq!(bus.detached, [3]);
        // Swapped for another between two looks: gone, then set up again.
        bus.plug(3, HIGH_SPEED);
        hub.report(0x81, &[1 << 3], 0, &mut input);
        hub.tick(&mut bus, 0, &mut input);
        bus.plug(3, LOW_SPEED);
        hub.report(0x81, &[1 << 3], 0, &mut input);
        hub.tick(&mut bus, 0, &mut input);
        assert_eq!(bus.detached, [3, 3]);
        assert_eq!(bus.attached.last(), Some(&(3, context::LOW_SPEED)));
        assert!(input.is_empty(), "a hub gives no input");
    }

    #[test]
    fn a_superspeed_hub_learns_its_depth() {
        let mut hub = probe(&device(), &hub_interface()).unwrap();
        let mut bus = PretendHub::new();
        bus.superspeed = true;
        bus.plug(1, 0);
        hub.start(&mut bus).unwrap();
        assert_eq!(bus.sent[0], set_hub_depth(1));
        assert_eq!(bus.sent[1], get_hub_descriptor(true, 16));
        hub.tick(&mut bus, 0, &mut Vec::new());
        assert_eq!(bus.attached, [(1, context::SUPER_SPEED)]);
    }

    #[test]
    fn descriptors_and_features() {
        assert_eq!(parse_hub_descriptor(&[9, 0x29, 7, 0x60, 0, 0x32, 0, 0, 0xFF]), Some((7, 3, 100)));
        assert_eq!(parse_hub_descriptor(&[12, 0x2A, 4, 0, 0, 10, 0, 0, 0, 0, 0, 0]), Some((4, 0, 20)));
        assert_eq!(parse_hub_descriptor(&[9, 0x02, 7, 0, 0, 0, 0]), None);
        assert_eq!(parse_hub_descriptor(&[9, 0x29]), None);
        assert_eq!(change_features(0b1_0001, false), [16, 20]);
        assert_eq!(change_features(0b1111_1111, false), [16, 17, 18, 19, 20]);
        assert_eq!(change_features(0b1110_0001, true), [16, 29, 25, 26]);
        assert_eq!(port_speed(0x0103, false), context::FULL_SPEED);
        assert_eq!(port_speed(0x0303, false), context::LOW_SPEED);
        assert_eq!(port_speed(0x0503, false), context::HIGH_SPEED);
        assert_eq!(port_speed(0x0203, true), context::SUPER_SPEED);
        assert_eq!(get_port_status(3).bytes(), [0xA3, 0, 0, 0, 3, 0, 4, 0]);
        assert_eq!(set_port_feature(PORT_RESET, 2).bytes(), [0x23, 3, 4, 0, 2, 0, 0, 0]);
        assert_eq!(clear_port_feature(C_BH_PORT_RESET, 1).bytes(), [0x23, 1, 29, 0, 1, 0, 0, 0]);
        assert_eq!(set_hub_depth(2).bytes(), [0x20, 12, 2, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn what_the_driver_takes() {
        assert!(probe(&device(), &Interface { class: 3, ..hub_interface() }).is_none());
        assert!(probe(&device(), &Interface { alternate: 1, ..hub_interface() }).is_none());
        assert!(probe(&device(), &Interface { endpoints: Vec::new(), ..hub_interface() }).is_none());
    }
}
