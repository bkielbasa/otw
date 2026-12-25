//! OTW's device tree (#2071, #2118): the root, the display device (the
//! Basic Display Driver, `gpu`) under it and the monitor (`monitor`)
//! under that, as SETUPAPI (`devinfo`) and CFGMGR32 (`cfgmgr`) see them,
//! and their registry keys.
//!
//! A device's keys are Windows' layout: its hardware key is `Device
//! Parameters` under its instance ID's key in
//! `HKLM\SYSTEM\CurrentControlSet\Enum`, its software (driver) key its
//! `SPDRP_DRIVER` under `...\Control\Class`. The display device's and
//! the monitor's are always there (the monitor's holds its EDID, made
//! from the mode on the screen each time it is opened); the root has no
//! driver key and a hardware key only once one is made (measured on the
//! runners, scripts/windows-oracle/dev2118.c: `CM_Open_DevNode_Key` with
//! `RegDisposition_OpenAlways` makes it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{gpu, monitor, ApiContext};

/// The Enum tree and the driver keys' parent.
pub const ENUM_KEY: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Enum";
pub const CLASS_KEYS: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class";
/// The hardware key's name under the instance's key.
pub const DEVICE_PARAMETERS: &str = "Device Parameters";
const REG_BINARY: u32 = 3;

/// A device of OTW's tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Root,
    Display,
    Monitor,
}

/// The display device's DevInst (Windows' are small numbers), the
/// root's (the runners' were 51 to 57: any number) and the monitor's.
pub const DISPLAY_DEVINST: u32 = 1;
pub const ROOT_DEVINST: u32 = 2;
pub const MONITOR_DEVINST: u32 = 3;
/// The root's ID.
pub const ROOT_ID: &str = r"HTREE\ROOT\0";
/// The Basic Display Driver's ID as the lists spell it (its registry
/// key's case; `CM_Get_Device_ID` gives it in upper case).
pub const LISTED_DISPLAY_ID: &str = r"ROOT\BasicDisplay\0000";
/// GUID_DEVINTERFACE_DISPLAY_ADAPTER: the display device's interface.
pub const DISPLAY_ADAPTER_INTERFACE: &str = "{5b45201d-f2f2-4f3b-85bb-30ff1f953599}";
/// The display adapter interface's path, as the runners give the Basic
/// Display Driver's, and as `CM_Get_Device_Interface_List` spells it.
pub const DISPLAY_INTERFACE_PATH: &str = r"\\?\root#basicdisplay#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}";
pub const LISTED_DISPLAY_INTERFACE_PATH: &str = r"\\?\ROOT#BasicDisplay#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}";

/// Which key of a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// `DIREG_DEV`, `CM_REGISTRY_HARDWARE`.
    Hardware,
    /// `DIREG_DRV`, `CM_REGISTRY_SOFTWARE`.
    Software,
}

impl Device {
    /// Every device, in the order the lists give them (the runners list
    /// the Basic Display Driver before the root).
    pub const ALL: [Device; 3] = [Device::Display, Device::Monitor, Device::Root];

    pub fn devinst(self) -> u32 {
        match self {
            Device::Root => ROOT_DEVINST,
            Device::Display => DISPLAY_DEVINST,
            Device::Monitor => MONITOR_DEVINST,
        }
    }

    pub fn of_devinst(devinst: u32) -> Option<Device> {
        Device::ALL.into_iter().find(|d| d.devinst() == devinst)
    }

    /// The device of an instance ID, in any case.
    pub fn of_id(id: &str) -> Option<Device> {
        Device::ALL.into_iter().find(|d| d.instance_id().eq_ignore_ascii_case(id))
    }

    /// Its instance ID in upper case (`CM_Get_Device_ID`,
    /// `SetupDiGetDeviceInstanceId`).
    pub fn instance_id(self) -> &'static str {
        match self {
            Device::Root => ROOT_ID,
            Device::Display => gpu::INSTANCE_ID,
            Device::Monitor => monitor::INSTANCE_ID,
        }
    }

    /// Its instance ID as the lists and the registry spell it.
    pub fn listed_id(self) -> &'static str {
        match self {
            Device::Root => ROOT_ID,
            Device::Display => LISTED_DISPLAY_ID,
            Device::Monitor => monitor::LISTED_ID,
        }
    }

    /// Its class (the root has none: GUID_NULL).
    pub fn class(self) -> [u8; 16] {
        match self {
            Device::Root => [0; 16],
            Device::Display => gpu::class_guid(),
            Device::Monitor => gpu::guid_bytes(monitor::CLASS),
        }
    }

    /// Its one interface: (class, path as SETUPAPI gives it, as CFGMGR32
    /// lists it).
    pub fn interface(self) -> Option<(&'static str, &'static str, &'static str)> {
        match self {
            Device::Root => None,
            Device::Display => Some((DISPLAY_ADAPTER_INTERFACE, DISPLAY_INTERFACE_PATH, LISTED_DISPLAY_INTERFACE_PATH)),
            Device::Monitor => Some((monitor::INTERFACE, monitor::INTERFACE_PATH, monitor::LISTED_INTERFACE_PATH)),
        }
    }

    /// Whether it has an interface of the class `guid`.
    pub fn has_interface(self, guid: [u8; 16]) -> bool {
        self.interface().is_some_and(|(class, _, _)| gpu::guid_bytes(class) == guid)
    }

    /// The device whose interface has this path (either spelling).
    pub fn of_interface_path(path: &str) -> Option<Device> {
        Device::ALL.into_iter().find(|d| d.interface().is_some_and(|(_, own, _)| own.eq_ignore_ascii_case(path)))
    }

    /// A property (`SetupDiGetDeviceRegistryProperty`): the root has none.
    pub fn property(self, property: u32) -> Option<(u32, Vec<u8>)> {
        match self {
            Device::Root => None,
            Device::Display => gpu::property(property),
            Device::Monitor => monitor::property(property),
        }
    }

    /// `CM_Get_DevNode_Status`'s status, as the runners' root's, Basic
    /// Display Driver's and monitor's.
    pub fn status(self) -> u32 {
        match self {
            Device::Root => 0x4180_000A,
            Device::Display => 0x4180_000B,
            Device::Monitor => monitor::STATUS,
        }
    }

    pub fn parent(self) -> Option<Device> {
        match self {
            Device::Root => None,
            Device::Display => Some(Device::Root),
            Device::Monitor => Some(Device::Display),
        }
    }

    pub fn child(self) -> Option<Device> {
        match self {
            Device::Root => Some(Device::Display),
            Device::Display => Some(Device::Monitor),
            Device::Monitor => None,
        }
    }

    /// Its driver key, relative to the Class key.
    fn driver(self) -> Option<&'static str> {
        match self {
            Device::Root => None,
            Device::Display => Some(gpu::DRIVER),
            Device::Monitor => Some(monitor::DRIVER),
        }
    }

    /// A key's path: None for one it cannot have (the root's driver key).
    pub fn key_path(self, key: Key) -> Option<String> {
        match key {
            Key::Hardware => Some(format!(r"{ENUM_KEY}\{}\{DEVICE_PARAMETERS}", self.listed_id())),
            Key::Software => self.driver().map(|driver| format!(r"{CLASS_KEYS}\{driver}")),
        }
    }
}

/// A handle to a device's key, a new one each time, made if `create` (or
/// if it is one Windows always has: the display device's and the
/// monitor's); None where there is none. The monitor's hardware key gets
/// the EDID of the mode on the screen.
pub fn open_key(ctx: &ApiContext, device: Device, key: Key, create: bool) -> Option<u32> {
    let path = device.key_path(key)?;
    let always = device != Device::Root;
    if device == Device::Monitor && key == Key::Hardware {
        let edid = monitor::current_edid(ctx);
        if crate::win32::registry::query(&path, "EDID").is_none_or(|(_, data)| data != edid) {
            crate::win32::registry::set(&path, "EDID", REG_BINARY, &edid);
        }
    }
    crate::win32::registry::open_key(&path, create || always)
}
