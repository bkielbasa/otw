//! SETUPAPI's device information sets against what the Windows runners
//! answered (#2071, scripts/windows-oracle/dev2071.c): each test replays
//! the probe's calls through the subsystem's entry point, as a 32-bit
//! and as a 64-bit program (whose structures are above 4 GiB), and
//! compares the results with the probe's lines in `testdata`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{gpu::guid_bytes, nt6::testing::{High, Sparse}, ApiContext, GuestMemory, GuestMemoryAt};

const X86: &str = include_str!("testdata/dev2071-x86.txt");
const X64: &str = include_str!("testdata/dev2071-x64.txt");

const UNKNOWN: &str = "{2071d00d-0123-4567-89ab-cdef01234567}";
const DISK_IF: &str = "{53f56307-b6bf-11d0-94f2-00a0c91efb8b}";
const DISPLAY_IF: &str = "{5b45201d-f2f2-4f3b-85bb-30ff1f953599}";
const DISPLAY_CLASS: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
const SYSTEM_CLASS: &str = "{4d36e97d-e325-11ce-bfc1-08002be10318}";

const DIGCF_DEFAULT: u64 = 0x1;
const DIGCF_PRESENT: u64 = 0x2;
const DIGCF_ALLCLASSES: u64 = 0x4;
const DIGCF_PROFILE: u64 = 0x8;
const DIGCF_DEVICEINTERFACE: u64 = 0x10;

/// The probe's lines: key to the rest of the line.
fn lines(text: &str) -> HashMap<String, String> {
    text.lines().filter_map(|line| line.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// A 32- or a 64-bit process calling SETUPAPI, with a scratch area (in
/// a 64-bit one above 4 GiB, its low half 0).
pub(super) struct Proc {
    pub(super) ctx: ApiContext,
    pub(super) m: Box<dyn GuestMemory>,
    pub(super) x64: bool,
    base: u64,
    expect: HashMap<String, String>,
}

impl Proc {
    fn new(x64: bool) -> Self {
        Self::with(x64, X86, X64)
    }

    /// One whose probe's lines are `x86`'s or `x64`'s.
    pub(super) fn with(x64: bool, x86: &str, x64_lines: &str) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let (m, base): (Box<dyn GuestMemory>, u64) = if x64 { (Box::new(High::new()), 0x8_0000_0000) } else { (Box::new(Sparse::new(4)), 0x10_0000) };
        Self { ctx, m, x64, base, expect: lines(if x64 { x64_lines } else { x86 }) }
    }

    fn both() -> [Self; 2] {
        [Self::new(false), Self::new(true)]
    }

    /// `dll!name(args)`: the value as the program sees it, its last error.
    pub(super) fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        let dll = if name.starts_with("CM_") {
            "CFGMGR32.dll"
        } else if name.starts_with("Reg") {
            "ADVAPI32.dll"
        } else if name.contains("Display") || name.starts_with("GetMonitorInfo") || name.starts_with("MonitorFrom") {
            // (The display configuration's tests, `nt6::dispconfig`.)
            "USER32.dll"
        } else {
            "SETUPAPI.dll"
        };
        self.ctx.shared.borrow_mut().last_error = 0xDEAD;
        let import = ImportName::ByName(name.into());
        let args = if self.x64 {
            Args::new(args.to_vec(), true)
        } else {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            assert_eq!(SystemCalls::arg_count(&self.ctx, dll, &import), Some(narrow.len()), "{name}'s 32-bit slots");
            Args::narrow(&narrow)
        };
        let outcome = SystemCalls::call(&self.ctx, self.m.as_mut(), dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    pub(super) fn at(&self, offset: u64) -> u64 {
        self.base + offset
    }

    pub(super) fn invalid(&self) -> u64 {
        if self.x64 { u64::MAX } else { u64::from(u32::MAX) }
    }

    /// A handle as the probe prints it.
    fn kind(&self, handle: u64) -> &'static str {
        if handle == self.invalid() {
            "INVALID_HANDLE_VALUE"
        } else if handle == 0 {
            "NULL"
        } else {
            "set"
        }
    }

    /// A GUID in the scratch area at `offset`.
    pub(super) fn guid(&mut self, offset: u64, text: &str) -> u64 {
        let at = self.at(offset);
        let _ = self.m.write_bytes_at(at, &guid_bytes(text));
        at
    }

    /// Text for an A or a W function at `offset`.
    pub(super) fn text(&mut self, offset: u64, text: &str, wide: bool) -> u64 {
        let at = self.at(offset);
        let bytes: Vec<u8> = if wide { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { text.bytes().chain([0]).collect() };
        let _ = self.m.write_bytes_at(at, &bytes);
        at
    }

    pub(super) fn data_size(&self) -> u32 {
        if self.x64 { 32 } else { 28 }
    }

    /// An SP_DEVINFO_DATA or SP_DEVICE_INTERFACE_DATA at `offset`, its
    /// `cbSize` `size`.
    pub(super) fn data(&mut self, offset: u64, size: u32) -> u64 {
        let at = self.at(offset);
        let _ = self.m.write_bytes_at(at, &[0; 64]);
        let _ = self.m.write_u32_at(at, size);
        at
    }

    /// A line of the probe's, if it printed it.
    pub(super) fn line_opt(&self, key: &str) -> Option<String> {
        self.expect.get(key).cloned()
    }

    /// How many devices a set has (walked with SetupDiEnumDeviceInfo).
    pub(super) fn count_devices(&mut self, set: u64) -> u32 {
        let size = self.data_size();
        let mut n = 0;
        loop {
            let data = self.data(0x880, size);
            if self.call("SetupDiEnumDeviceInfo", &[set, u64::from(n), data]).0 == 0 {
                return n;
            }
            n += 1;
        }
    }

    pub(super) fn line(&self, key: &str) -> String {
        self.expect.get(key).unwrap_or_else(|| panic!("no {key} in the probe's output")).clone()
    }

    /// What the probe's `count` prints for a set: devices (and
    /// interfaces of `interface`) as 0, 1, 2-3 or many, and the error
    /// that ends each walk.
    fn count(&mut self, set: u64, interface: Option<&str>) -> (String, Option<String>) {
        let bucket = |n: u32| match n {
            0 => "0",
            1 => "1",
            2 | 3 => "2-3",
            _ => "many",
        };
        let size = self.data_size();
        let mut n = 0;
        let end = loop {
            let data = self.data(0x800, size);
            let (ok, error) = self.call("SetupDiEnumDeviceInfo", &[set, u64::from(n), data]);
            if ok == 0 {
                break error;
            }
            n += 1;
        };
        let devices = format!("{} end={end}", bucket(n));
        let interfaces = interface.map(|guid| {
            let class = self.guid(0x900, guid);
            let mut n = 0;
            let end = loop {
                let data = self.data(0x800, size);
                let (ok, error) = self.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, u64::from(n), data]);
                if ok == 0 {
                    break error;
                }
                n += 1;
            };
            format!("{} end={end}", bucket(n))
        });
        (devices, interfaces)
    }
}

/// The probe's `classdevs` cases: (key, class, enumerator, flags, the
/// interface class it counts).
fn cases() -> Vec<(&'static str, Option<&'static str>, Option<&'static str>, u64, Option<&'static str>)> {
    let i = DIGCF_DEVICEINTERFACE;
    let p = DIGCF_PRESENT;
    vec![
        ("unknown.0", Some(UNKNOWN), None, 0, Some(UNKNOWN)),
        ("unknown.present", Some(UNKNOWN), None, p, Some(UNKNOWN)),
        ("unknown.interface", Some(UNKNOWN), None, i, Some(UNKNOWN)),
        ("unknown.interface_present", Some(UNKNOWN), None, i | p, Some(UNKNOWN)),
        ("unknown.allclasses", Some(UNKNOWN), None, DIGCF_ALLCLASSES, None),
        ("unknown.profile", Some(UNKNOWN), None, DIGCF_PROFILE, None),
        ("unknown.default", Some(UNKNOWN), None, DIGCF_DEFAULT, None),
        ("unknown.badflag", Some(UNKNOWN), None, 0x100, None),
        ("null.0", None, None, 0, None),
        ("null.present", None, None, p, None),
        ("null.interface", None, None, i, None),
        ("null.interface_present", None, None, i | p, None),
        ("null.allclasses", None, None, DIGCF_ALLCLASSES, None),
        ("null.allclasses_present", None, None, DIGCF_ALLCLASSES | p, None),
        ("null.allclasses_interface", None, None, DIGCF_ALLCLASSES | i | p, Some(DISK_IF)),
        ("null.allclasses_interface_unknown", None, None, DIGCF_ALLCLASSES | i | p, Some(UNKNOWN)),
        ("enum_root.allclasses", None, Some("ROOT"), DIGCF_ALLCLASSES, None),
        ("enum_nosuch.allclasses", None, Some("NOSUCHENUM"), DIGCF_ALLCLASSES, None),
        ("enum_nosuch.allclasses_present", None, Some("NOSUCHENUM"), DIGCF_ALLCLASSES | p, None),
        ("enum_nosuchid.allclasses", None, Some(r"ROOT\NOSUCH\0000"), DIGCF_ALLCLASSES, None),
        ("enum_nosuch.unknown", Some(UNKNOWN), Some("NOSUCHENUM"), 0, None),
        ("enum_nosuch.unknown_interface", Some(UNKNOWN), Some("NOSUCHENUM"), i, Some(UNKNOWN)),
        ("enum_empty.allclasses", None, Some(""), DIGCF_ALLCLASSES, None),
        ("disk_if.interface_present", Some(DISK_IF), None, i | p, Some(DISK_IF)),
        ("display_if.interface_present", Some(DISPLAY_IF), None, i | p, Some(DISPLAY_IF)),
        ("camera_if.interface_present", Some("{e5323777-f976-4f5b-9b55-b94699c46e44}"), None, i | p, Some("{e5323777-f976-4f5b-9b55-b94699c46e44}")),
        ("capture_if.interface_present", Some("{65e8773d-8f56-11d0-a3b9-00a0c9223196}"), None, i | p, Some("{65e8773d-8f56-11d0-a3b9-00a0c9223196}")),
        ("hid_if.interface_present", Some("{4d1e55b2-f16f-11cf-88cb-001111000030}"), None, i | p, Some("{4d1e55b2-f16f-11cf-88cb-001111000030}")),
        ("display_class.present", Some(DISPLAY_CLASS), None, p, None),
        ("media_class.present", Some("{4d36e96c-e325-11ce-bfc1-08002be10318}"), None, p, None),
        ("camera_class.present", Some("{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}"), None, p, None),
        ("image_class.present", Some("{6bdd1fc6-810f-11d0-bec7-08002be2092f}"), None, p, None),
        ("bluetooth_class.present", Some("{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}"), None, p, None),
        ("bluetooth_class.0", Some("{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}"), None, 0, None),
    ]
}

#[test]
fn get_class_devs_gives_a_set_or_fails_as_the_runners() {
    for mut proc in Proc::both() {
        for (key, class, enumerator, flags, interface) in cases() {
            for wide in [false, true] {
                let which = if wide { "W" } else { "A" };
                let class_at = class.map_or(0, |guid| proc.guid(0x100, guid));
                let enum_at = enumerator.map_or(0, |text| proc.text(0x200, text, wide));
                let (set, error) = proc.call(if wide { "SetupDiGetClassDevsW" } else { "SetupDiGetClassDevsA" }, &[class_at, enum_at, 0, flags]);
                let got = format!("{} err={error}", proc.kind(set));
                assert_eq!(got, proc.line(&format!("{key}.{which}")), "{key} {which}, 64-bit {}", proc.x64);
                if set == proc.invalid() {
                    continue;
                }
                // Where the runner had no devices (or interfaces), neither
                // has OTW; where it had some, OTW has its display device
                // or none.
                let (devices, interfaces) = proc.count(set, interface);
                let want = proc.line(&format!("{key}.{which}.devices"));
                if want.starts_with("0 ") {
                    assert_eq!(devices, want, "{key} {which} devices");
                }
                assert!(devices.ends_with("end=259"), "{key}: {devices}");
                if let Some(interfaces) = interfaces {
                    let want = proc.line(&format!("{key}.{which}.interfaces"));
                    if want.starts_with("0 ") {
                        assert_eq!(interfaces, want, "{key} {which} interfaces");
                    }
                }
                let (ok, error) = proc.call("SetupDiDestroyDeviceInfoList", &[set]);
                if !wide {
                    assert_eq!(format!("{ok} err={error}"), proc.line(&format!("{key}.A.destroy")), "{key}");
                }
            }
        }
    }
}

#[test]
fn otw_lists_its_display_device_where_the_runners_list_basic_display() {
    for mut proc in Proc::both() {
        // tree.classdevs: (NULL, enumerator, ALLCLASSES): an instance ID
        // or the root's is no enumerator; the enumerator and device
        // name is the device; ROOT has it among others.
        let enumerators = [r"ROOT\BASICDISPLAY\0000", r"root\basicdisplay\0000", r"ROOT\BasicDisplay", "ROOT", r"HTREE\ROOT\0"];
        for (i, name) in enumerators.into_iter().enumerate() {
            let at = proc.text(0x200, name, false);
            let (set, error) = proc.call("SetupDiGetClassDevsA", &[0, at, 0, DIGCF_ALLCLASSES]);
            let devices = if set == proc.invalid() { "0".to_string() } else { proc.count(set, None).0.split(' ').next().unwrap().to_string() };
            let want = proc.line(&format!("tree.classdevs[{i}]"));
            let got = format!("{} err={error} devices={devices}", proc.kind(set));
            if want.ends_with("devices=many") {
                assert_eq!(got, want.replace("many", "1"), "{name}: OTW's one root device");
            } else {
                assert_eq!(got, want, "{name}");
            }
        }
        // The display adapter interfaces of the device by its instance ID.
        let class = proc.guid(0x100, DISPLAY_IF);
        let id = proc.text(0x200, r"ROOT\BASICDISPLAY\0000", true);
        let (set, error) = proc.call("SetupDiGetClassDevsW", &[class, id, 0, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT]);
        let (_, interfaces) = proc.count(set, Some(DISPLAY_IF));
        assert_eq!(
            format!("{} err={error} interfaces={}", proc.kind(set), interfaces.unwrap().split(' ').next().unwrap()),
            proc.line("tree.display_if_of_basicdisplay")
        );
        // Its one device: System class.
        let size = proc.data_size();
        let device = proc.data(0x300, size);
        assert_eq!(proc.call("SetupDiEnumDeviceInfo", &[set, 0, device]), (1, 0));
        let class_system = proc.m.read_bytes_at(device + 4, 16).unwrap() == guid_bytes(SYSTEM_CLASS);
        assert!(proc.line("tree.dif.devices").starts_with(&format!("1 devinst_is_dn=1 class_display=0 class_system={}", class_system as u8)));
        // Its interface, active; of the device too; none of another class.
        let interface = proc.data(0x400, size);
        let (ok, _) = proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, 0, interface]);
        let flags = proc.m.read_u32_at(interface + 20).unwrap();
        assert_eq!(format!("{ok} flags={flags:#x}"), proc.line("tree.dif.if0"));
        let mine = proc.data(0x500, size);
        let (ok, error) = proc.call("SetupDiEnumDeviceInterfaces", &[set, device, class, 0, mine]);
        assert_eq!(format!("{ok} err={error}"), proc.line("tree.dif.if0_of_device"));
        let other = proc.guid(0x180, UNKNOWN);
        let (ok, error) = proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, other, 0, mine]);
        assert_eq!(format!("{ok} err={error}"), proc.line("tree.dif.other_guid"));

        // The detail's two calls, W and A, and the device filled in.
        let need = proc.at(0x600);
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, 0, 0, need, 0]);
        let needed = proc.m.read_u32_at(need).unwrap();
        assert_eq!(format!("{ok} err={error} need={needed}"), proc.line("tree.dif.detail.query"));
        let detail = proc.at(0x1000);
        let _ = proc.m.write_u32_at(detail, if proc.x64 { 8 } else { 6 });
        let device2 = proc.data(0x700, size);
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, detail, 1024, need, device2]);
        let path = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), detail + 4));
        let devinst_is_dn = proc.m.read_u32_at(device2 + 20) == proc.m.read_u32_at(device + 20);
        assert_eq!(
            format!("{ok} err={error} need={} devinst_is_dn={} path={path}", proc.m.read_u32_at(need).unwrap(), devinst_is_dn as u8),
            proc.line("tree.dif.detail")
        );
        let _ = proc.m.write_u32_at(detail, if proc.x64 { 8 } else { 5 });
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailA", &[set, interface, detail, 1024, need, 0]);
        let path_a = String::from_utf8(crate::win32::read_cstr_at(proc.m.as_mut(), detail + 4)).unwrap();
        assert_eq!(format!("{ok} err={error} need={} path={path_a}", proc.m.read_u32_at(need).unwrap()), proc.line("tree.dif.detailA"));

        // The device's instance ID: its characters and terminator.
        let (ok, error) = proc.call("SetupDiGetDeviceInstanceIdW", &[set, device, 0, 0, need]);
        assert_eq!(format!("{ok} err={error} need={}", proc.m.read_u32_at(need).unwrap()), proc.line("tree.dif.instid.query"));
        let buffer = proc.at(0x1800);
        let (ok, error) = proc.call("SetupDiGetDeviceInstanceIdW", &[set, device, buffer, 256, need]);
        let id = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer));
        assert_eq!(format!("{ok} err={error} id={id}"), proc.line("tree.dif.instid"));
        let (ok, error) = proc.call("SetupDiGetDeviceInstanceIdW", &[proc.invalid(), device, buffer, 256, need]);
        assert_eq!(format!("{ok} err={error}"), proc.line("tree.sd.instid.invalid"));
        // No default display adapter interface.
        let (set2, error) = proc.call("SetupDiGetClassDevsW", &[class, 0, 0, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT | DIGCF_DEFAULT]);
        assert_eq!(format!("{} err={error}", proc.kind(set2)), proc.line("tree.display_if_default"));
    }
}

#[test]
fn enumerations_look_at_their_structure_only_in_a_set_with_devices() {
    for mut proc in Proc::both() {
        let unknown = proc.guid(0x100, UNKNOWN);
        let display_if = proc.guid(0x120, DISPLAY_IF);
        let (empty, _) = proc.call("SetupDiGetClassDevsW", &[unknown, 0, 0, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT]);
        // The runners' disk interfaces are OTW's display adapter one.
        let (full, _) = proc.call("SetupDiGetClassDevsW", &[display_if, 0, 0, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT]);
        let invalid = proc.invalid();
        for (key, set, class) in [("empty_if", empty, unknown), ("disk_if", full, display_if), ("invalid", invalid, unknown), ("nullset", 0, unknown)] {
            for size in [0, 1, 24, 28, 32, 36, 64] {
                let data = proc.data(0x800, size);
                let (ok, error) = proc.call("SetupDiEnumDeviceInfo", &[set, 0, data]);
                assert_eq!(format!("{ok} err={error}"), proc.line(&format!("{key}.enuminfo.cb{size}")), "{key} cb {size}, 64-bit {}", proc.x64);
                let data = proc.data(0x800, size);
                let (ok, error) = proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, 0, data]);
                assert_eq!(format!("{ok} err={error}"), proc.line(&format!("{key}.enumif.cb{size}")), "{key} cb {size}, 64-bit {}", proc.x64);
            }
            let (ok, error) = proc.call("SetupDiEnumDeviceInfo", &[set, 0, 0]);
            assert_eq!(format!("{ok} err={error}"), proc.line(&format!("{key}.enuminfo.null")), "{key}");
            let (ok, error) = proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, 0, 0]);
            assert_eq!(format!("{ok} err={error}"), proc.line(&format!("{key}.enumif.null")), "{key}");
            let size = proc.data_size();
            let data = proc.data(0x800, size);
            let (ok, error) = proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, 0, 0, data]);
            assert_eq!(format!("{ok} err={error}"), proc.line(&format!("{key}.enumif.nullguid")), "{key}");
            let (ok, error) = proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, 5000, data]);
            assert_eq!(format!("{ok} err={error}"), proc.line(&format!("{key}.enumif.index5")), "{key}");
        }
    }
}

#[test]
fn made_sets_their_class_and_destroying_them() {
    for mut proc in Proc::both() {
        let (set, error) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
        assert_eq!(format!("{} err={error}", proc.kind(set)), proc.line("create.null"));
        let (devices, interfaces) = proc.count(set, Some(UNKNOWN));
        assert_eq!(devices, proc.line("create.null.devices"));
        assert_eq!(interfaces.unwrap(), proc.line("create.null.interfaces"));
        let out = proc.at(0x300);
        let (ok, error) = proc.call("SetupDiGetDeviceInfoListClass", &[set, out]);
        assert_eq!(format!("{ok} err={error} nullguid=1"), proc.line("create.null.classinfo"));
        let (ok, error) = proc.call("SetupDiDestroyDeviceInfoList", &[set]);
        assert_eq!(format!("{ok} err={error}"), proc.line("create.null.destroy"));
        // Destroyed, it is no set.
        assert_eq!(proc.call("SetupDiDestroyDeviceInfoList", &[set]), (0, 6));

        let unknown = proc.guid(0x100, UNKNOWN);
        let (set, error) = proc.call("SetupDiCreateDeviceInfoList", &[unknown, 0]);
        assert_eq!(format!("{} err={error}", proc.kind(set)), proc.line("create.unknown"));
        let (ok, error) = proc.call("SetupDiGetDeviceInfoListClass", &[set, out]);
        let same = proc.m.read_bytes_at(out, 16).unwrap() == guid_bytes(UNKNOWN);
        assert_eq!(format!("{ok} err={error} same={}", same as u8), proc.line("create.unknown.classinfo"));
        let (set, error) = proc.call("SetupDiCreateDeviceInfoListExW", &[0, 0, 0, 0]);
        assert_eq!(format!("{} err={error}", proc.kind(set)), proc.line("createexw.null"));
        for (name, key) in [("SetupDiGetClassDevsExW", "classdevsexw.unknown"), ("SetupDiGetClassDevsExA", "classdevsexa.unknown")] {
            let (set, error) = proc.call(name, &[unknown, 0, 0, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, 0, 0, 0]);
            assert_eq!(format!("{} err={error}", proc.kind(set)), proc.line(key));
        }
        // A set for one class has it; one of all classes none.
        let system = proc.guid(0x140, SYSTEM_CLASS);
        let (set, error) = proc.call("SetupDiGetClassDevsW", &[system, 0, 0, DIGCF_PRESENT]);
        let (ok, error2) = proc.call("SetupDiGetDeviceInfoListClass", &[set, out]);
        let same = proc.m.read_bytes_at(out, 16).unwrap() == guid_bytes(SYSTEM_CLASS);
        assert_eq!(format!("{} err={error} listclass={ok} err={error2:#x} same={}", proc.kind(set), same as u8), proc.line("tree.system_class_set"));
        let root = proc.text(0x200, r"ROOT\BasicDisplay", true);
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[0, root, 0, DIGCF_ALLCLASSES]);
        let (ok, error) = proc.call("SetupDiGetDeviceInfoListClass", &[set, out]);
        assert_eq!(format!("{ok} err={error:#x}"), proc.line("tree.sd.listclass"));

        let invalid = proc.invalid();
        for (set, key) in [(invalid, "destroy.invalid"), (0, "destroy.null"), (proc.at(0x5000), "destroy.junk")] {
            let (ok, error) = proc.call("SetupDiDestroyDeviceInfoList", &[set]);
            assert_eq!(format!("{ok} err={error}"), proc.line(key), "{key}");
        }
    }
}

#[test]
fn a_device_s_properties_are_found_by_its_reserved_field() {
    for mut proc in Proc::both() {
        let size = proc.data_size();
        // No device of an empty set; no set.
        let (empty, _) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
        let data = proc.data(0x300, size);
        let (ty, need, buffer) = (proc.at(0x400), proc.at(0x408), proc.at(0x1000));
        for (name, key) in [("SetupDiGetDeviceRegistryPropertyW", "prop.empty_set.W"), ("SetupDiGetDeviceRegistryPropertyA", "prop.empty_set.A")] {
            let (ok, error) = proc.call(name, &[empty, data, 0, ty, buffer, 512, need]);
            assert!(proc.line(key).starts_with(&format!("{ok} err={error}")), "{key}");
        }
        let (ok, error) = proc.call("SetupDiGetDeviceRegistryPropertyW", &[empty, 0, 0, ty, buffer, 512, need]);
        assert_eq!(format!("{ok} err={error}"), proc.line("prop.empty_set.nulldata"));
        let invalid = proc.invalid();
        let (ok, error) = proc.call("SetupDiGetDeviceRegistryPropertyW", &[invalid, data, 0, ty, buffer, 512, need]);
        assert_eq!(format!("{ok} err={error}"), proc.line("prop.invalid_set"));

        // The display device (the runners': a disk).
        let root = proc.text(0x200, "ROOT", true);
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[0, root, 0, DIGCF_ALLCLASSES]);
        let device = proc.data(0x300, size);
        assert_eq!(proc.call("SetupDiEnumDeviceInfo", &[set, 0, device]), (1, 0));
        let prop = |proc: &mut Proc, name: &str, property: u64, buffer: u64, room: u64| {
            let _ = proc.m.write_u32_at(ty, 0xDEAD);
            proc.call(name, &[set, device, property, ty, buffer, room, need])
        };
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyW", 0, 0, 0);
        let (kind, size_w) = (proc.m.read_u32_at(ty).unwrap(), proc.m.read_u32_at(need).unwrap());
        assert_eq!(format!("{ok} err={error} type={kind} size_even={}", (size_w % 2 == 0) as u8), proc.line("prop.W.desc.query"));
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyW", 0, buffer, 0);
        assert_eq!(format!("{ok} err={error}"), proc.line("prop.W.desc.buf_nonnull_0"));
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyW", 0, 0, 100);
        assert_eq!(format!("{ok} err={error}"), proc.line("prop.W.desc.nullbuf_size"));
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyW", 0, buffer, 4096);
        let got = proc.m.read_u32_at(need).unwrap();
        let tail = proc.m.read_bytes_at(buffer + u64::from(got) - 2, 2).unwrap();
        assert_eq!(format!("{ok} err={error} terminated={}", (tail == [0, 0]) as u8), proc.line("prop.W.desc.full"));
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyA", 0, 0, 0);
        assert_eq!(format!("{ok} err={error}"), proc.line("prop.A.desc.query"));
        let size_a = proc.m.read_u32_at(need).unwrap();
        assert_eq!(format!("{}", i64::from(size_a) * 2 - i64::from(size_w)), proc.line("prop.A.desc.size_vs_W"));
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyW", 1, 0, 0);
        assert_eq!(format!("{ok} err={error} type={}", proc.m.read_u32_at(ty).unwrap()), proc.line("prop.W.hwid.query"));
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyW", 0x1D, buffer, 4096);
        assert_eq!(format!("{ok} err={error}"), proc.line("prop.W.0x1D_absent"));
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyW", 0x100, buffer, 4096);
        assert_eq!(format!("{ok} err={error:#x}"), proc.line("prop.W.0x100_bad"));
        // A wrong cbSize; a DevInst that is none (the Reserved field
        // names the device).
        let _ = proc.m.write_u32_at(device, 0);
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyW", 0, buffer, 4096);
        assert_eq!(format!("{ok} err={error}"), proc.line("prop.W.cb0"));
        let _ = proc.m.write_u32_at(device, size);
        let _ = proc.m.write_u32_at(device + 20, 0x7FFF_FFF0);
        let (ok, error) = prop(&mut proc, "SetupDiGetDeviceRegistryPropertyW", 0, buffer, 4096);
        assert_eq!(format!("{ok} err={error:#x}"), proc.line("prop.W.baddevinst"));
    }
}

#[test]
fn interface_detail_checks_its_sizes_as_the_runners() {
    for mut proc in Proc::both() {
        let size = proc.data_size();
        let class = proc.guid(0x100, DISPLAY_IF);
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[class, 0, 0, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT]);
        let interface = proc.data(0x300, size);
        assert_eq!(proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, 0, interface]), (1, 0));
        let need = proc.at(0x400);
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, 0, 0, need, 0]);
        assert_eq!(format!("{ok} err={error}"), proc.line("detail.W.size_query"));
        let needed = u64::from(proc.m.read_u32_at(need).unwrap());
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, 0, 100, need, 0]);
        assert_eq!(format!("{ok} err={error}"), proc.line("detail.W.nullbuf_size"));
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, 0, 0, 0, 0]);
        assert_eq!(format!("{ok} err={error}"), proc.line("detail.W.nullneed_nullbuf"));
        let detail = proc.at(0x1000);
        for cb in [0u32, 4, 5, 6, 8, 12] {
            let _ = proc.m.write_bytes_at(detail, &[0; 512]);
            let _ = proc.m.write_u32_at(detail, cb);
            let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, detail, needed, need, 0]);
            assert_eq!(format!("{ok} err={error}"), proc.line(&format!("detail.W.cb{cb}")), "W cb {cb}, 64-bit {}", proc.x64);
            let _ = proc.m.write_bytes_at(detail, &[0; 512]);
            let _ = proc.m.write_u32_at(detail, cb);
            let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailA", &[set, interface, detail, 4096, need, 0]);
            assert_eq!(format!("{ok} err={error}"), proc.line(&format!("detail.A.cb{cb}")), "A cb {cb}, 64-bit {}", proc.x64);
        }
        let _ = proc.m.write_u32_at(detail, if proc.x64 { 8 } else { 6 });
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, detail, needed - 2, need, 0]);
        assert_eq!(format!("{ok} err={error}"), proc.line("detail.W.short"));
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailA", &[set, interface, 0, 0, need, 0]);
        assert_eq!(format!("{ok} err={error}"), proc.line("detail.A.size_query"));
        // The device's SP_DEVINFO_DATA comes with the size query; its
        // cbSize is checked.
        let device = proc.data(0x500, size);
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, 0, 0, need, device]);
        let filled = proc.m.read_u32_at(device + 20).unwrap() != 0 && proc.m.read_bytes_at(device + 4, 16).unwrap() == guid_bytes(SYSTEM_CLASS);
        assert_eq!(format!("{ok} err={error}"), proc.line("detail.W.devinfo_sizequery").split(" devinst").next().unwrap());
        assert!(filled);
        let device = proc.data(0x500, 0);
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, 0, 0, need, device]);
        assert_eq!(format!("{ok} err={error}"), proc.line("detail.W.devinfo_cb0"));
        // The sizes the probe's structures have.
        assert_eq!(proc.line("sizeof.SP_DEVINFO_DATA"), size.to_string());
        assert_eq!(proc.line("sizeof.SP_DEVICE_INTERFACE_DATA"), size.to_string());
        let ptr = if proc.x64 { 8 } else { 4 };
        assert_eq!(proc.line("sizeof.SP_DEVICE_INTERFACE_DETAIL_DATA_A"), super::devinfo::detail_size(ptr, false).to_string());
        assert_eq!(proc.line("sizeof.SP_DEVICE_INTERFACE_DETAIL_DATA_W"), super::devinfo::detail_size(ptr, true).to_string());
    }
}

#[test]
fn interfaces_and_devices_open_into_a_set_by_path_and_id() {
    let paths = [
        r"\\?\root#basicdisplay#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}",
        r"\\?\ROOT#BasicDisplay#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}",
        r"\\?\root#nosuch#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}",
        r"\\?\root#basicdisplay#0000#{2071d00d-0123-4567-89ab-cdef01234567}",
        "not a path",
        "",
    ];
    for mut proc in Proc::both() {
        let size = proc.data_size();
        for (i, path) in paths.into_iter().enumerate() {
            let (set, _) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
            let at = proc.text(0x200, path, true);
            let interface = proc.data(0x300, size);
            let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[set, at, 0, interface]);
            let flags = if ok == 1 { proc.m.read_u32_at(interface + 20).unwrap() } else { 0 };
            let devices = proc.count(set, None).0.split(' ').next().unwrap().to_string();
            assert_eq!(format!("{ok} err={error:#x} flags={flags:#x} devices={devices}"), proc.line(&format!("open.if[{i}]")), "{path}");
            if i == 0 {
                let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[set, at, 0, interface]);
                assert_eq!(format!("{ok} err={error:#x}"), proc.line("open.if.again"));
                assert_eq!(proc.count(set, None).0, "1 end=259", "opened again: the device it has");
                let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[set, at, 0, 0]);
                assert_eq!(format!("{ok} err={error:#x}"), proc.line("open.if.nullout"));
                let bad = proc.data(0x380, 0);
                let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[set, at, 0, bad]);
                assert_eq!(format!("{ok} err={error:#x}"), proc.line("open.if.cb0"));
                // The interface opened is the one the set enumerates: its
                // detail is the path.
                let need = proc.at(0x400);
                assert_eq!(proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, 0, 0, need, 0]), (0, 122));
                let device = proc.data(0x500, size);
                assert_eq!(proc.call("SetupDiEnumDeviceInfo", &[set, 0, device]), (1, 0));
                let (ok, error) = proc.call("SetupDiDeleteDeviceInfo", &[set, device]);
                let after = proc.count(set, None).0.split(' ').next().unwrap().to_string();
                assert_eq!(format!("{ok} err={error:#x} devices_after={after}"), proc.line("open.delete"));
                let (ok, error) = proc.call("SetupDiDeleteDeviceInfo", &[set, device]);
                assert_eq!(format!("{ok} err={error:#x}"), proc.line("open.delete_again"));
            }
        }
        let at = proc.text(0x200, paths[0], true);
        let interface = proc.data(0x300, size);
        let invalid = proc.invalid();
        let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[invalid, at, 0, interface]);
        assert_eq!(format!("{ok} err={error:#x}"), proc.line("open.if.invalid_set"));

        // By instance ID (the empty one, the root's, with dev2118's in
        // `devinfo_open_tests`).
        let ids = [r"ROOT\BASICDISPLAY\0000", r"root\basicdisplay\0000", r"ROOT\NOSUCH\0000", "not an id", ""];
        for (i, id) in ids.into_iter().enumerate() {
            let (set, _) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
            let at = proc.text(0x200, id, true);
            let device = proc.data(0x300, size);
            let (ok, error) = proc.call("SetupDiOpenDeviceInfoW", &[set, at, 0, 0, device]);
            if ok == 1 {
                let devinst = proc.m.read_u32_at(device + 20).unwrap();
                let system = proc.m.read_bytes_at(device + 4, 16).unwrap() == guid_bytes(SYSTEM_CLASS);
                // (The probe's first two such lines.)
                let raw = if proc.x64 { X64 } else { X86 };
                assert!(raw.contains(&format!("open.info.devinst_nonzero={} class_system={}\nopen.info[{i}]", (devinst != 0) as u8, system as u8)));
            }
            let devices = proc.count(set, None).0.split(' ').next().unwrap().to_string();
            assert_eq!(format!("{ok} err={error:#x} devices={devices}"), proc.line(&format!("open.info[{i}]")), "{id}");
            if i == 0 {
                let (ok, error) = proc.call("SetupDiOpenDeviceInfoW", &[set, at, 0, 0, 0]);
                assert_eq!(format!("{ok} err={error:#x}"), proc.line("open.info.again_null"));
            }
        }
        let at = proc.text(0x200, ids[0], true);
        let device = proc.data(0x300, size);
        let (ok, error) = proc.call("SetupDiOpenDeviceInfoW", &[invalid, at, 0, 0, device]);
        assert_eq!(format!("{ok} err={error:#x}"), proc.line("open.info.invalid_set"));
        let display = proc.guid(0x100, DISPLAY_CLASS);
        let (set, _) = proc.call("SetupDiCreateDeviceInfoList", &[display, 0]);
        let (ok, error) = proc.call("SetupDiOpenDeviceInfoW", &[set, at, 0, 0, device]);
        assert_eq!(format!("{ok} err={error:#x}"), proc.line("open.info.other_class"));
    }
}

/// A CONFIGRET as the probe prints it.
fn cr(value: u64) -> String {
    format!("{value:#x}")
}

#[test]
fn cfgmgr_lists_are_empty_for_what_otw_lacks_and_check_their_room() {
    const LIST_PRESENT: u64 = 0; // CM_GET_DEVICE_INTERFACE_LIST_PRESENT
    for mut proc in Proc::both() {
        let len = proc.at(0x100);
        let size = |proc: &mut Proc, name: &str, filter: Option<&str>, flags: u64, wide: bool| {
            let at = filter.map_or(0, |text| proc.text(0x200, text, wide));
            let _ = proc.m.write_u32_at(len, 0xDEAD);
            let (r, _) = proc.call(name, &[len, at, flags]);
            (r, proc.m.read_u32_at(len).unwrap())
        };
        let (r, n) = size(&mut proc, "CM_Get_Device_ID_List_SizeW", None, 0, true);
        assert_eq!(format!("{} len_nonzero={}", cr(r), (n > 1) as u8), proc.line("cm.idlist_size.none"));
        for (key, name, filter, flags, wide) in [
            ("cm.idlist_size.enum_nosuch", "CM_Get_Device_ID_List_SizeW", "NOSUCHENUM", 0x1, true),
            ("cm.idlist_size.class_unknown", "CM_Get_Device_ID_List_SizeW", UNKNOWN, 0x200, true),
            ("cm.idlist_size.class_unknown_present", "CM_Get_Device_ID_List_SizeW", UNKNOWN, 0x300, true),
            ("cm.idlist_size.service_nosuch", "CM_Get_Device_ID_List_SizeW", r"NOSUCHENUM\X\0", 0x2, true),
            ("cm.idlist_size.A.enum_nosuch", "CM_Get_Device_ID_List_SizeA", "NOSUCHENUM", 0x1, false),
            ("tree.list.enum_instance", "CM_Get_Device_ID_List_SizeW", r"ROOT\BASICDISPLAY\0000", 0x1, true),
        ] {
            let (r, n) = size(&mut proc, name, Some(filter), flags, wide);
            assert_eq!(format!("{} len={n}", cr(r)), proc.line(key), "{key}");
        }
        let (r, _) = proc.call("CM_Get_Device_ID_List_SizeW", &[0, 0, 0]);
        assert_eq!(cr(r), proc.line("cm.idlist_size.nullout"));
        let (r, n) = size(&mut proc, "CM_Get_Device_ID_List_SizeW", Some("{4d36e97d-e325-11ce-bfc1-08002be10318}"), 0x200, true);
        assert_eq!(format!("{} len_gt1={}", cr(r), (n > 1) as u8), proc.line("tree.list.class_system"));

        // An empty list is one NUL; too small a buffer; the whole list.
        let buffer = proc.at(0x1000);
        let filter = proc.text(0x200, UNKNOWN, true);
        let _ = proc.m.write_bytes_at(buffer, &[0x55, 0, 0x55, 0]);
        let (r, _) = proc.call("CM_Get_Device_ID_ListW", &[filter, buffer, 256, 0x200]);
        let (first, second) = (proc.m.read_u16_at(buffer).unwrap(), proc.m.read_u16_at(buffer + 2).unwrap());
        assert_eq!(format!("{} first={first} second={second}", cr(r)), proc.line("cm.idlist.class_unknown"));
        let (r, _) = proc.call("CM_Get_Device_ID_ListW", &[0, buffer, 2, 0]);
        assert_eq!(cr(r), proc.line("cm.idlist.small"));
        let (_, n) = size(&mut proc, "CM_Get_Device_ID_List_SizeW", None, 0, true);
        let (r, _) = proc.call("CM_Get_Device_ID_ListW", &[0, buffer, u64::from(n), 0]);
        assert_eq!(cr(r), proc.line("cm.idlist.full"));
        // Each ID with its terminator, one more at the end; Windows' own
        // spelt as the runners spell them.
        let units: Vec<u16> = (0..u64::from(n)).map(|i| proc.m.read_u16_at(buffer + 2 * i).unwrap()).collect();
        assert_eq!(units.last(), Some(&0));
        let ids: Vec<String> = String::from_utf16(&units[..units.len() - 1]).unwrap().split_terminator('\0').map(str::to_string).collect();
        assert_eq!(proc.line("tree.list.first_is_htree_root"), format!("{} has_basicdisplay=0 all_upper=0 size_is_sum_plus1=1", (ids[0] == r"HTREE\ROOT\0") as u8));
        let raw = if proc.x64 { X64 } else { X86 };
        // (OTW's monitor is its own, #2118: not the runners'.)
        for id in ids.iter().filter(|id| id.as_str() != crate::win32::monitor::LISTED_ID) {
            assert!(raw.contains(&format!("]={id}\n")), "{id} as the runners spell it");
        }
        let root = proc.text(0x200, "root", true);
        let (_, _) = proc.call("CM_Get_Device_ID_List_SizeW", &[len, root, 0x1]);
        let (r, _) = proc.call("CM_Get_Device_ID_ListW", &[root, buffer, 256, 0x1]);
        assert_eq!(r, 0);
        assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer)), proc.line("tree.list.enum_root.entry"));

        // Interface lists.
        let unknown = proc.guid(0x300, UNKNOWN);
        for (key, name) in [("cm.iflist_size.unknown", "CM_Get_Device_Interface_List_SizeW"), ("cm.iflist_size.A.unknown", "CM_Get_Device_Interface_List_SizeA")] {
            let _ = proc.m.write_u32_at(len, 0xDEAD);
            let (r, _) = proc.call(name, &[len, unknown, 0, LIST_PRESENT]);
            assert_eq!(format!("{} len={}", cr(r), proc.m.read_u32_at(len).unwrap()), proc.line(key));
        }
        let nosuch = proc.text(0x200, r"NOSUCH\X\0", true);
        let (r, _) = proc.call("CM_Get_Device_Interface_List_SizeW", &[len, unknown, nosuch, LIST_PRESENT]);
        assert_eq!(format!("{} len={}", cr(r), proc.m.read_u32_at(len).unwrap()), proc.line("cm.iflist_size.unknown_nosuchdev"));
        let _ = proc.m.write_bytes_at(buffer, &[0x55, 0, 0x55, 0]);
        let (r, _) = proc.call("CM_Get_Device_Interface_ListW", &[unknown, 0, buffer, 256, LIST_PRESENT]);
        let (first, second) = (proc.m.read_u16_at(buffer).unwrap(), proc.m.read_u16_at(buffer + 2).unwrap());
        assert_eq!(format!("{} first={first} second={second}", cr(r)), proc.line("cm.iflist.unknown"));
        let (r, _) = proc.call("CM_Get_Device_Interface_ListW", &[unknown, 0, buffer, 0, LIST_PRESENT]);
        assert_eq!(cr(r), proc.line("cm.iflist.unknown_len0"));
        // The display device's display adapter interface (the runners'
        // disks: too small a buffer).
        let display_if = proc.guid(0x320, DISPLAY_IF);
        let id = proc.text(0x200, r"ROOT\BASICDISPLAY\0000", true);
        let (r, _) = proc.call("CM_Get_Device_Interface_List_SizeW", &[len, display_if, id, LIST_PRESENT]);
        assert_eq!(format!("{} len={}", cr(r), proc.m.read_u32_at(len).unwrap()), proc.line("tree.iflist_size.display_of_basicdisplay"));
        let (r, _) = proc.call("CM_Get_Device_Interface_ListW", &[display_if, id, buffer, 256, LIST_PRESENT]);
        let first = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer));
        assert_eq!(format!("{} first={first}", cr(r)), proc.line("tree.iflist.display_of_basicdisplay"));
        let (r, _) = proc.call("CM_Get_Device_Interface_ListW", &[display_if, 0, buffer, 1, LIST_PRESENT]);
        assert_eq!(cr(r), proc.line("cm.iflist.disk_len1"));
    }
}

#[test]
fn cfgmgr_finds_the_root_and_the_display_device() {
    for mut proc in Proc::both() {
        let dn = proc.at(0x100);
        let locate = |proc: &mut Proc, id: Option<&str>, wide: bool| {
            let at = id.map_or(0, |text| proc.text(0x200, text, wide));
            let _ = proc.m.write_u32_at(dn, 0xDEAD);
            let (r, _) = proc.call(if wide { "CM_Locate_DevNodeW" } else { "CM_Locate_DevNodeA" }, &[dn, at, 0]);
            (r, proc.m.read_u32_at(dn).unwrap())
        };
        let (r, root) = locate(&mut proc, None, true);
        assert_eq!(format!("{} dn_nonzero={}", cr(r), (root != 0) as u8), proc.line("cm.locate.root"));
        for (key, id, wide) in [
            ("cm.locate.nosuch", r"ROOT\NOSUCH\0000", true),
            ("cm.locate.malformed", "not a device id", true),
            ("cm.locate.A.nosuch", r"ROOT\NOSUCH\0000", false),
        ] {
            let (r, got) = locate(&mut proc, Some(id), wide);
            assert_eq!(format!("{} dn={got:#x}", cr(r)), proc.line(key), "{key}");
        }
        assert_eq!(cr(locate(&mut proc, Some(r"ROOT\BasicDisplay"), true).0), proc.line("tree.locate.hwid"));
        assert_eq!(cr(locate(&mut proc, Some(r"root\basicdisplay\0000"), true).0), proc.line("tree.locate.lowercase"));
        let (r, display) = locate(&mut proc, Some(r"ROOT\BASICDISPLAY\0000"), true);
        assert_eq!(cr(r), proc.line("tree.locate.display"));
        assert_eq!(cr(proc.call("CM_Locate_DevNodeW", &[0, 0, 0]).0), proc.line("cm.locate.nullout"));

        // IDs, their sizes, a buffer of just the characters.
        let buffer = proc.at(0x1000);
        let (r, _) = proc.call("CM_Get_Device_IDW", &[u64::from(root), buffer, 256, 0]);
        let id = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer));
        assert_eq!(format!("{} id={id}", cr(r)), proc.line("cm.root.id"));
        let len = proc.at(0x110);
        for (devinst, key) in [(display, "tree.display.id_size"), (root, "tree.root.id_size")] {
            let (r, _) = proc.call("CM_Get_Device_ID_Size", &[len, u64::from(devinst), 0]);
            assert_eq!(format!("{} len={}", cr(r), proc.m.read_u32_at(len).unwrap()), proc.line(key));
        }
        let chars = u64::from(proc.m.read_u32_at(len).unwrap());
        let _ = proc.call("CM_Get_Device_ID_Size", &[len, u64::from(display), 0]);
        let chars_display = u64::from(proc.m.read_u32_at(len).unwrap());
        assert_eq!(chars, 12);
        assert_eq!(cr(proc.call("CM_Get_Device_IDW", &[u64::from(display), buffer, chars_display, 0]).0), proc.line("tree.display.id_exact"));
        assert_eq!(cr(proc.call("CM_Get_Device_IDW", &[u64::from(display), buffer, chars_display - 1, 0]).0), proc.line("tree.display.id_short"));
        let (r, _) = proc.call("CM_Get_Device_IDW", &[u64::from(display), buffer, 256, 0]);
        let id = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer));
        assert_eq!(format!("{} is_display={}", cr(r), (id == r"ROOT\BASICDISPLAY\0000") as u8), proc.line("tree.display.id"));
        let (r, _) = proc.call("CM_Get_Device_IDA", &[u64::from(display), buffer, 256, 0]);
        let id = String::from_utf8(crate::win32::read_cstr_at(proc.m.as_mut(), buffer)).unwrap();
        assert_eq!(format!("{} is_display={}", cr(r), (id == r"ROOT\BASICDISPLAY\0000") as u8), proc.line("tree.display.idA"));
        assert_eq!(cr(proc.call("CM_Get_Device_IDW", &[0x7FFF_FFF0, buffer, 256, 0]).0), proc.line("cm.id.baddevinst"));

        // Status; parent and child.
        let (status, problem) = (proc.at(0x120), proc.at(0x124));
        for (devinst, key) in [(root, "cm.root.status"), (display, "tree.display.status")] {
            let (r, _) = proc.call("CM_Get_DevNode_Status", &[status, problem, u64::from(devinst), 0]);
            let got = format!("{} status={:#x} problem={}", cr(r), proc.m.read_u32_at(status).unwrap(), proc.m.read_u32_at(problem).unwrap());
            assert_eq!(got, proc.line(key));
        }
        assert_eq!(cr(proc.call("CM_Get_DevNode_Status", &[status, problem, 0x7FFF_FFF0, 0]).0), proc.line("cm.status.baddevinst"));
        let out = proc.at(0x130);
        assert_eq!(cr(proc.call("CM_Get_Child", &[out, u64::from(root), 0]).0), proc.line("cm.root.child"));
        assert_eq!(cr(proc.call("CM_Get_Parent", &[out, u64::from(root), 0]).0), proc.line("cm.root.parent"));
        let (r, _) = proc.call("CM_Get_Parent", &[out, u64::from(display), 0]);
        assert_eq!(format!("{} is_root={}", cr(r), (proc.m.read_u32_at(out) == Some(root)) as u8), proc.line("tree.display.parent"));
        // The runners' Basic Display Driver has no child: their monitor is
        // their Hyper-V screen adapter's. OTW's screen is the Basic
        // Display Driver's, so its monitor is that device's child (#2118).
        assert_eq!(proc.line("tree.display.child"), cr(0xD));
        let (r, _) = proc.call("CM_Get_Child", &[out, u64::from(display), 0]);
        assert_eq!((r, proc.m.read_u32_at(out)), (0, Some(crate::win32::devnode::MONITOR_DEVINST)));
        // The SetupDi DevInst is the same device's.
        let enumerator = proc.text(0x200, r"ROOT\BasicDisplay", true);
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[0, enumerator, 0, DIGCF_ALLCLASSES]);
        let size = proc.data_size();
        let data = proc.data(0x300, size);
        let (ok, _) = proc.call("SetupDiEnumDeviceInfo", &[set, 0, data]);
        let same = proc.m.read_u32_at(data + 20) == Some(display);
        let system = proc.m.read_bytes_at(data + 4, 16).unwrap() == guid_bytes(SYSTEM_CLASS);
        assert_eq!(format!("{ok} devinst_is_dn={} class_system={}", same as u8, system as u8), proc.line("tree.sd.enum"));
    }
}
