//! What a USB class driver (HID, hubs, later mass storage...) sees of the USB
//! core: control requests to its device, the reports its endpoints bring,
//! and where its input goes. The host controller driver (xHCI, later
//! others) implements the other side. Pure: class drivers are tested with
//! a pretend device.

use alloc::boxed::Box;
use alloc::vec::Vec;

use super::descriptor::{DeviceDescriptor, Endpoint, Interface, Setup};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsbError {
    /// The device refused the request.
    Stall,
    /// No answer in time.
    Timeout,
    /// The controller reported this completion code.
    Failed(u8),
    /// The device is not there any more.
    Gone,
    /// What a class driver cannot work with.
    Unsupported,
}

/// Input for the desktop, in the form the PS/2 devices give it where they
/// can (scan codes of set 1), so that both take the same path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    /// A scan code byte (set 1, E0 prefixes as their own byte).
    Scan(u8),
    /// A mouse moved (screen directions: y grows downwards), turned its
    /// wheel (notches, positive away from the user) or horizontal wheel
    /// (`pan`, positive to the right), or its buttons changed (bit 0 left,
    /// 1 right, 2 middle).
    Relative { dx: i32, dy: i32, wheel: i32, pan: i32, buttons: u8 },
    /// A tablet's pointer is at (x, y), 0..=0x7FFF across the screen.
    Absolute { x: u16, y: u16, wheel: i32, pan: i32, buttons: u8 },
}

/// Where a device is, for the host controller driver to reach it again
/// when the kernel stops (a crash report written to a USB disk, #1188):
/// its controller (in the order they started) and slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevicePlace {
    pub controller: u8,
    pub slot: u8,
}

/// Control requests to the device (its endpoint 0).
pub trait Control {
    /// A request with data from the device; how many bytes came.
    fn control_in(&mut self, setup: Setup, buffer: &mut [u8]) -> Result<usize, UsbError>;
    /// A request with data (maybe none) to the device.
    fn control_out(&mut self, setup: Setup, data: &[u8]) -> Result<(), UsbError>;

    /// Send `data` on endpoint `endpoint` (bulk or interrupt, going out:
    /// one the function's `endpoints` named).
    fn send(&mut self, _endpoint: u8, _data: &[u8]) -> Result<(), UsbError> {
        Err(UsbError::Unsupported)
    }

    /// `send`, waiting up to `timeout_ms` for it to go (a disk may take
    /// seconds over a write).
    fn send_within(&mut self, endpoint: u8, data: &[u8], _timeout_ms: u32) -> Result<(), UsbError> {
        self.send(endpoint, data)
    }
    /// Read up to `buffer.len()` bytes from endpoint `endpoint` (bulk, going
    /// in, of a function that reads `on_request`); how many came (fewer:
    /// the device ended the transfer with a short packet).
    fn receive(&mut self, _endpoint: u8, _buffer: &mut [u8], _timeout_ms: u32) -> Result<usize, UsbError> {
        Err(UsbError::Unsupported)
    }
    /// Take endpoint `endpoint` out of its halt (after a stall), or back to
    /// its start after a transfer that never ended: what the controller
    /// keeps of it (a transfer left over, the data toggle) and the device's
    /// side (CLEAR_FEATURE ENDPOINT_HALT).
    fn clear_halt(&mut self, _endpoint: u8) -> Result<(), UsbError> {
        Err(UsbError::Unsupported)
    }

    /// The streams open on bulk endpoint `endpoint` (numbered 1 to this;
    /// 0: none, one ring).
    fn streams(&self, _endpoint: u8) -> u16 {
        0
    }
    /// Start a transfer on bulk endpoint `endpoint` (stream `stream`, or
    /// 0) and not wait for it: out, `data`; in, up to `length` bytes. One
    /// at a time on each endpoint; `collect` waits for it.
    fn submit(&mut self, _endpoint: u8, _stream: u16, _data: &[u8], _length: usize) -> Result<(), UsbError> {
        Err(UsbError::Unsupported)
    }
    /// Wait up to `timeout_ms` for the transfer submitted on `endpoint`:
    /// how many bytes moved (in: copied to `into`). On a timeout it is
    /// still there (`cancel` gives it up).
    fn collect(&mut self, _endpoint: u8, _into: &mut [u8], _timeout_ms: u32) -> Result<usize, UsbError> {
        Err(UsbError::Unsupported)
    }
    /// Give up the transfer submitted on `endpoint`, if any.
    fn cancel(&mut self, _endpoint: u8) {}
    /// The most one transfer may move on this device's bulk endpoints.
    fn max_transfer(&self) -> usize {
        64 * 1024
    }

    /// Where the device is (None: a controller that cannot reach it once
    /// the kernel has stopped).
    fn place(&self) -> Option<DevicePlace> {
        None
    }

    // For hubs (the others leave these be).

    /// Wait (for ports to power up, a port reset).
    fn sleep_ms(&mut self, _ms: u32) {}
    /// The device's speed (as xHCI numbers them: `context::FULL_SPEED`...).
    fn speed(&self) -> u8 {
        0
    }
    /// How many hubs are between the device and the controller.
    fn depth(&self) -> u8 {
        0
    }
    /// The device is a hub with `ports` ports and this transaction
    /// translator think time (0-3).
    fn set_hub(&mut self, _ports: u8, _think_time: u8) -> Result<(), UsbError> {
        Ok(())
    }
    /// A device of `speed` came on (enabled, reset) port `port` of this hub:
    /// the core sets it up, soon.
    fn child_attached(&mut self, _port: u8, _speed: u8) {}
    /// The device on port `port` of this hub is gone.
    fn child_detached(&mut self, _port: u8) {}
}

/// One interface of a device, driven by a class driver.
pub trait Function {
    fn name(&self) -> &'static str;
    /// The endpoints to open. What interrupt and bulk endpoints going in
    /// bring is handed to `report`; those going out take `Control::send`.
    fn endpoints(&self) -> Vec<Endpoint>;
    /// Whether the function reads its endpoints going in itself, when it
    /// wants to (`Control::receive`: a disk's answers), instead of being
    /// handed whatever comes (`report`).
    fn on_request(&self) -> bool {
        false
    }
    /// Set the device up (after its configuration is chosen and the
    /// endpoints are open).
    fn start(&mut self, control: &mut dyn Control) -> Result<(), UsbError>;
    /// Data from an endpoint going in (interrupt or bulk).
    fn report(&mut self, endpoint: u8, data: &[u8], now_us: u64, input: &mut Vec<InputEvent>);
    /// Called often (every millisecond or so): timed work (key repeat) and
    /// requests that wait for a moment outside `report` (lights).
    fn tick(&mut self, control: &mut dyn Control, now_us: u64, input: &mut Vec<InputEvent>);
    /// The device went away.
    fn removed(&mut self, input: &mut Vec<InputEvent>);
}

/// A class driver: takes the interfaces it drives.
pub type Probe = fn(&DeviceDescriptor, &Interface) -> Option<Box<dyn Function>>;
