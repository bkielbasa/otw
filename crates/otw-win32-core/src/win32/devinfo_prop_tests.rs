//! SetupDiGetDevicePropertyW of the display device against Windows'
//! answers to `gui2261b.c`'s `devprop` part
//! (testdata/gui2261b-windows.txt), as a 32-bit and a 64-bit program
//! (whose structures and buffers are above 4 GiB) call it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::property;
use crate::win32::devinfo_tests::Proc;
use crate::win32::devnode::Device;
use crate::win32::gpu::guid_bytes;
use crate::win32::gui2261b_lines::windows;
use crate::win32::GuestMemoryAt;

const DEVICE: &str = "{a45c254e-df1c-4efd-8020-67d146a850e0}";
const NAME: &str = "{b725f130-47ef-101a-a5f1-02608c9eebac}";
const INSTANCE: &str = "{78c34fc8-104a-4aca-9ea4-524d52996e57}";
const RELATIONS: &str = "{4340a6c5-93fa-4706-972c-7b648008a5a7}";
const NO_KEY: &str = "{22610000-0b0b-4c4c-8d8d-0123456789ab}";

const KEY: u64 = 0x300;
const TYPE: u64 = 0x340;
const NEEDED: u64 = 0x350;
const BUFFER: u64 = 0x400;
const UNTOUCHED: u32 = 0x5A5A_5A5A;

/// A set with the display device opened in it, and its SP_DEVINFO_DATA.
fn display(proc: &mut Proc) -> (u64, u64) {
    let (set, _) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
    let id = proc.text(0x200, crate::win32::gpu::INSTANCE_ID, true);
    let size = proc.data_size();
    let data = proc.data(0x100, size);
    assert_eq!(proc.call("SetupDiOpenDeviceInfoW", &[set, id, 0, 0, data]), (1, 0));
    (set, data)
}

/// What a call may leave out or change.
#[derive(Clone, Copy)]
struct Ask {
    room: u32,
    buffer: bool,
    kind: bool,
    needed: bool,
    flags: u64,
}

const WHOLE: Ask = Ask { room: 512, buffer: true, kind: true, needed: true, flags: 0 };

/// SetupDiGetDevicePropertyW as the probe prints it (without the data).
fn ask(proc: &mut Proc, set: u64, data: u64, format: &str, pid: u32, how: Ask) -> String {
    let key = proc.guid(KEY, format);
    let (kind_at, needed_at, buffer) = (proc.at(TYPE), proc.at(NEEDED), proc.at(BUFFER));
    proc.m.write_u32_at(key + 16, pid).unwrap();
    proc.m.write_u32_at(kind_at, UNTOUCHED).unwrap();
    proc.m.write_u32_at(needed_at, UNTOUCHED).unwrap();
    proc.m.write_bytes_at(buffer, &[0x5A; 512]).unwrap();
    let args = [
        set,
        data,
        key,
        if how.kind { kind_at } else { 0 },
        if how.buffer { buffer } else { 0 },
        if how.buffer { u64::from(how.room) } else { 0 },
        if how.needed { needed_at } else { 0 },
        how.flags,
    ];
    let (ok, error) = proc.call("SetupDiGetDevicePropertyW", &args);
    let mut line = format!("ok={ok} err={}", if error == 0 { "0".to_string() } else { format!("{error:#x}") });
    let (kind, needed) = (proc.m.read_u32_at(kind_at).unwrap(), proc.m.read_u32_at(needed_at).unwrap());
    let written = proc.m.read_bytes_at(buffer, 16).unwrap() != [0x5A; 16];
    if how.kind {
        line += &if kind == UNTOUCHED { " type untouched".to_string() } else { format!(" type={kind:#x}") };
    }
    if how.needed {
        line += &if needed == UNTOUCHED { " needed untouched".to_string() } else { format!(" needed={needed}") };
    }
    if ok == 0 && how.buffer && !written {
        line += " buffer untouched";
    } else if ok == 1 && !how.needed {
        line += if written { " buffer written" } else { " buffer untouched" };
    }
    line
}

#[test]
fn the_display_devices_properties_are_given_by_their_keys() {
    for x64 in [false, true] {
        let mut proc = Proc::with(x64, "", "");
        let (set, data) = display(&mut proc);
        for (case, format, pid) in [
            ("DeviceDesc", DEVICE, 2),
            ("HardwareIds", DEVICE, 3),
            ("CompatibleIds", DEVICE, 4),
            ("Service", DEVICE, 6),
            ("Class", DEVICE, 9),
            ("FriendlyName", DEVICE, 14),
            ("NAME", NAME, 10),
            ("InstanceId", INSTANCE, 256),
            ("Parent", RELATIONS, 8),
            ("a key there is not", NO_KEY, 2),
            ("pid 0 of the device group", DEVICE, 0),
            ("pid 999 of the device group", DEVICE, 999),
        ] {
            assert_eq!(ask(&mut proc, set, data, format, pid, WHOLE), windows(&format!("devprop display {case}")), "{case} (x64 {x64})");
        }
        // The class: a GUID's 16 bytes, not its text.
        let line = ask(&mut proc, set, data, DEVICE, 10, WHOLE);
        let guid: Vec<String> = proc.m.read_bytes_at(proc.at(BUFFER), 16).unwrap().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(format!("{line} data {}", guid.join(" ")), windows("devprop display ClassGuid"));
        // The parent: the root, a string with its terminator.
        ask(&mut proc, set, data, RELATIONS, 8, WHOLE);
        let parent = proc.m.read_bytes_at(proc.at(BUFFER), 26).unwrap();
        assert_eq!(parent, "HTREE\\ROOT\\0\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    }
}

#[test]
fn what_is_left_out_or_wrong_fails_as_on_windows() {
    for x64 in [false, true] {
        let mut proc = Proc::with(x64, "", "");
        let (set, data) = display(&mut proc);
        for (case, pid, how) in [
            ("DeviceDesc, no buffer", 2, Ask { buffer: false, ..WHOLE }),
            ("DeviceDesc, 2 bytes", 2, Ask { room: 2, ..WHOLE }),
            ("DeviceDesc, no type", 2, Ask { kind: false, ..WHOLE }),
            ("DeviceDesc, no needed", 2, Ask { needed: false, ..WHOLE }),
            ("DeviceDesc, flags 1", 2, Ask { flags: 1, ..WHOLE }),
            ("ClassGuid, 4 bytes", 10, Ask { room: 4, ..WHOLE }),
        ] {
            assert_eq!(ask(&mut proc, set, data, DEVICE, pid, how), windows(&format!("devprop display {case}")), "{case} (x64 {x64})");
        }
        // The SP_DEVINFO_DATA short or absent, and what is no set.
        let size = proc.data_size();
        let short = proc.data(0x180, size - 4);
        assert_eq!(ask(&mut proc, set, short, DEVICE, 2, WHOLE), windows("devprop display, a short SP_DEVINFO_DATA"));
        assert_eq!(ask(&mut proc, set, 0, DEVICE, 2, WHOLE), windows("devprop display, no device"));
        assert_eq!(ask(&mut proc, 0, data, DEVICE, 2, WHOLE), windows("devprop no set"));
        assert_eq!(proc.call("SetupDiDestroyDeviceInfoList", &[set]).0, 1);
        assert_eq!(ask(&mut proc, set, data, DEVICE, 2, WHOLE), windows("devprop a set destroyed"));
    }
}

/// The monitor's, and what the root lacks: the same mapping.
#[test]
fn every_device_maps_its_registry_properties() {
    let device = guid_bytes(DEVICE);
    let (kind, bytes) = property(Device::Monitor, device, 10).expect("the monitor's class");
    assert_eq!((kind, bytes), (super::DEVPROP_TYPE_GUID, Device::Monitor.class().to_vec()));
    let (kind, parent) = property(Device::Monitor, guid_bytes(RELATIONS), 8).expect("the monitor's parent");
    assert_eq!(kind, super::DEVPROP_TYPE_STRING);
    assert_eq!(parent, Device::Display.instance_id().encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    assert_eq!(property(Device::Monitor, guid_bytes(RELATIONS), 9), None, "no children");
    assert_eq!(property(Device::Root, device, 2), None, "the root has no properties");
    assert_eq!(property(Device::Root, guid_bytes(RELATIONS), 8), None, "nor a parent");
    assert_eq!(property(Device::Display, guid_bytes(NAME), 11), None);
}
