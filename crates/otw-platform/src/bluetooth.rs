//! Bluetooth as the system reports it: the adapter, the devices it found
//! or paired with, a pairing that waits for the user. What the kernel's
//! Bluetooth host (baremetal/src/bluetooth) and the library (the Settings
//! page, the tray icon) say to each other. Without a kernel (Linux), tests
//! describe the adapter with `set_test_status`.

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

/// A Bluetooth device address, as sent over the air (least significant
/// byte first); shown most significant first ("AA:BB:CC:DD:EE:FF").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Address(pub [u8; 6]);

impl Address {
    pub fn text(&self) -> String {
        let b = self.0;
        format!("{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", b[5], b[4], b[3], b[2], b[1], b[0])
    }

    /// From "AA:BB:CC:DD:EE:FF".
    pub fn parse(text: &str) -> Option<Self> {
        let mut bytes = [0u8; 6];
        let mut parts = text.trim().split(':');
        for i in (0..6).rev() {
            bytes[i] = u8::from_str_radix(parts.next()?, 16).ok()?;
        }
        parts.next().is_none().then_some(Self(bytes))
    }
}

/// What a device is (from its class of device, or its LE appearance).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceKind {
    Keyboard,
    Mouse,
    /// A keyboard with a pointer, a remote.
    Combo,
    Gamepad,
    Audio,
    Phone,
    Computer,
    #[default]
    Other,
}

impl DeviceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keyboard => "Keyboard",
            Self::Mouse => "Mouse",
            Self::Combo => "Keyboard and mouse",
            Self::Gamepad => "Game controller",
            Self::Audio => "Audio",
            Self::Phone => "Phone",
            Self::Computer => "Computer",
            Self::Other => "Device",
        }
    }

    /// Whether OTW can use it (HID: keyboards, mice).
    pub fn supported(self) -> bool {
        matches!(self, Self::Keyboard | Self::Mouse | Self::Combo | Self::Gamepad)
    }
}

/// A device found by a scan, or paired.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceStatus {
    pub address: Address,
    /// Bluetooth Low Energy (else classic, BR/EDR).
    pub le: bool,
    /// Its name ("" until it says).
    pub name: String,
    pub kind: DeviceKind,
    /// A key is kept for it: it reconnects after a restart.
    pub paired: bool,
    pub connected: bool,
    /// Being connected (asked to connect or pair, not up yet).
    pub connecting: bool,
    /// Signal strength of the last answer to a scan (dBm).
    pub rssi: Option<i8>,
    /// Its battery, in percent, where the device reports it (the GATT
    /// Battery Service, a HID battery strength report).
    pub battery: Option<u8>,
}

impl DeviceStatus {
    /// Its name, or its address while it has none.
    pub fn title(&self) -> String {
        if self.name.is_empty() {
            self.address.text()
        } else {
            self.name.clone()
        }
    }
}

/// A pairing that waits for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prompt {
    /// Both sides show this number: does the device show the same?
    Confirm { address: Address, name: String, passkey: u32 },
    /// Type this number on the device (a keyboard), then Enter.
    Type { address: Address, name: String, passkey: u32 },
    /// Pair with a device that cannot show or type anything (just works):
    /// asked so that nothing pairs without the user knowing.
    Accept { address: Address, name: String },
}

impl Prompt {
    pub fn address(&self) -> Address {
        match self {
            Self::Confirm { address, .. } | Self::Type { address, .. } | Self::Accept { address, .. } => *address,
        }
    }
}

/// The adapter and its devices now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// An adapter is there (and set up).
    pub present: bool,
    /// What it is ("Intel 8087:0026", "Realtek 0bda:8771", ...).
    pub adapter: String,
    pub address: Address,
    /// The radio is on.
    pub powered: bool,
    /// Looking for devices now.
    pub scanning: bool,
    /// Paired devices first, then those a scan found.
    pub devices: Vec<DeviceStatus>,
    pub prompt: Option<Prompt>,
    /// The last thing that went wrong or happened ("Pairing failed: ...").
    pub message: Option<String>,
    /// The device `message` says could not be connected or paired, when
    /// it says that (so that what asked can tell its request failed).
    pub failed: Option<Address>,
}

/// What the user asks of the adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Radio on or off.
    Power(bool),
    /// Start or stop looking for devices.
    Scan(bool),
    Pair { address: Address, le: bool },
    /// The answer to the prompt: pair, or not.
    Answer(bool),
    /// Forget a paired device (and disconnect it).
    Remove(Address),
    Disconnect(Address),
    /// Connect a paired device that is not connected.
    Connect(Address),
    /// Call a paired device this from now on (kept with its key).
    Rename { address: Address, name: String },
}

/// Bluetooth as the kernel provides it. Nothing here waits.
pub trait Bluetooth: Send + Sync {
    fn status(&self) -> Status;
    fn request(&self, request: Request);
}

#[cfg(feature = "std")]
thread_local! {
    static TEST_STATUS: ::std::cell::RefCell<Option<Status>> = const { ::std::cell::RefCell::new(None) };
    static TEST_REQUESTS: ::std::cell::RefCell<Vec<Request>> = const { ::std::cell::RefCell::new(Vec::new()) };
}

/// Make this the adapter this thread sees (tests; Linux has no kernel to
/// ask). None: no adapter.
#[cfg(feature = "std")]
pub fn set_test_status(status: Option<Status>) {
    TEST_STATUS.with(|s| *s.borrow_mut() = status);
}

/// The requests made on this thread so far (tests), taken.
#[cfg(feature = "std")]
pub fn take_test_requests() -> Vec<Request> {
    TEST_REQUESTS.with(|r| core::mem::take(&mut *r.borrow_mut()))
}

/// The adapter and its devices (no adapter: `present` false).
pub fn status() -> Status {
    #[cfg(not(feature = "std"))]
    {
        crate::system().bluetooth().map(|b| b.status()).unwrap_or_default()
    }
    #[cfg(feature = "std")]
    {
        TEST_STATUS.with(|s| s.borrow().clone()).unwrap_or_default()
    }
}

/// Ask the adapter something (nothing without one).
pub fn request(request: Request) {
    #[cfg(not(feature = "std"))]
    {
        if let Some(b) = crate::system().bluetooth() {
            b.request(request);
        }
    }
    #[cfg(feature = "std")]
    {
        TEST_REQUESTS.with(|r| r.borrow_mut().push(request));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_read_most_significant_byte_first() {
        let address = Address([0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
        assert_eq!(address.text(), "11:22:33:44:55:66");
        assert_eq!(Address::parse("11:22:33:44:55:66"), Some(address));
        assert_eq!(Address::parse("11:22:33:44:55"), None);
        assert_eq!(Address::parse("11:22:33:44:55:66:77"), None);
    }
}
