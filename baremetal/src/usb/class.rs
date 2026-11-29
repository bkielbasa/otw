//! What a USB class driver (HID, later mass storage...) sees of the USB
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
    /// A mouse moved (screen directions: y grows downwards) or its
    /// buttons changed (bit 0 left, 1 right, 2 middle).
    Relative { dx: i32, dy: i32, wheel: i32, buttons: u8 },
    /// A tablet's pointer is at (x, y), 0..=0x7FFF across the screen.
    Absolute { x: u16, y: u16, buttons: u8 },
}

/// Control requests to the device (its endpoint 0).
pub trait Control {
    /// A request with data from the device; how many bytes came.
    fn control_in(&mut self, setup: Setup, buffer: &mut [u8]) -> Result<usize, UsbError>;
    /// A request with data (maybe none) to the device.
    fn control_out(&mut self, setup: Setup, data: &[u8]) -> Result<(), UsbError>;
}

/// One interface of a device, driven by a class driver.
pub trait Function {
    fn name(&self) -> &'static str;
    /// The endpoints to open. What interrupt endpoints going in bring is
    /// handed to `report`.
    fn endpoints(&self) -> Vec<Endpoint>;
    /// Set the device up (after its configuration is chosen and the
    /// endpoints are open).
    fn start(&mut self, control: &mut dyn Control) -> Result<(), UsbError>;
    /// Data from an interrupt endpoint.
    fn report(&mut self, endpoint: u8, data: &[u8], now_us: u64, input: &mut Vec<InputEvent>);
    /// Called often (every millisecond or so): timed work (key repeat) and
    /// requests that wait for a moment outside `report` (lights).
    fn tick(&mut self, control: &mut dyn Control, now_us: u64, input: &mut Vec<InputEvent>);
    /// The device went away.
    fn removed(&mut self, input: &mut Vec<InputEvent>);
}

/// A class driver: takes the interfaces it drives.
pub type Probe = fn(&DeviceDescriptor, &Interface) -> Option<Box<dyn Function>>;
