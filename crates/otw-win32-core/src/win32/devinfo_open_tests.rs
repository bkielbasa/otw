//! A device's registry keys, the root and the monitor against what the
//! Windows runners answered (#2118, scripts/windows-oracle/dev2118.c):
//! each test replays the probe's calls through the subsystem's entry
//! point, as a 32-bit and as a 64-bit program (whose structures, names
//! and buffers are above 4 GiB), and compares the results with the
//! probe's lines in `testdata`. Qt 6's monitor lookup and libvpl's
//! driver-key lookup run as those programs make them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::devinfo_tests::Proc;
use crate::win32::{devnode, gpu, gpu::guid_bytes, monitor, GuestMemoryAt};

const X86: &str = include_str!("testdata/dev2118-x86.txt");
const X64: &str = include_str!("testdata/dev2118-x64.txt");

const MONITOR_IF: &str = "{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
const SYSTEM_CLASS: &str = "{4d36e97d-e325-11ce-bfc1-08002be10318}";

const DIGCF_PRESENT: u64 = 0x2;
const DIGCF_ALLCLASSES: u64 = 0x4;
const DIGCF_DEVICEINTERFACE: u64 = 0x10;
const DICS_FLAG_GLOBAL: u64 = 1;
const DICS_FLAG_CONFIGSPECIFIC: u64 = 2;
const DIREG_DEV: u64 = 1;
const DIREG_DRV: u64 = 2;
const DIREG_BOTH: u64 = 4;
const KEY_READ: u64 = 0x2_0019;
const CM_REGISTRY_SOFTWARE: u64 = 1;
const OPEN_ALWAYS: u64 = 0;
const OPEN_EXISTING: u64 = 1;

/// A process of each kind, on a drive of its own (the keys are in its
/// registry).
fn procs(tag: &str) -> (std::path::PathBuf, [Proc; 2]) {
    let root = crate::win32::crt::TestDir::drive(&format!("dev2118-{tag}")).kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    (root, [Proc::with(false, X86, X64), Proc::with(true, X86, X64)])
}

/// A handle as the probe prints SetupDiOpenDevRegKey's.
fn key_kind(proc: &Proc, key: u64) -> &'static str {
    if key == proc.invalid() {
        "INVALID_HANDLE_VALUE"
    } else if key == 0 {
        "NULL"
    } else {
        "key"
    }
}

/// The key a handle is, as a path.
fn key_path(key: u64) -> String {
    crate::win32::registry::handle_path(key as u32).expect("an open key").join("\\")
}

/// A set holding a device opened by its instance ID, and its
/// SP_DEVINFO_DATA at `offset`.
fn open_device(proc: &mut Proc, id: &str, offset: u64) -> (u64, u64) {
    let (set, _) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
    let at = proc.text(0x200, id, true);
    let size = proc.data_size();
    let data = proc.data(offset, size);
    assert_eq!(proc.call("SetupDiOpenDeviceInfoW", &[set, at, 0, 0, data]), (1, 0), "{id}");
    (set, data)
}

/// SetupDiOpenDevRegKey as the probe prints it, the key closed again.
fn dev_reg_key(proc: &mut Proc, set: u64, data: u64, scope: u64, profile: u64, kind: u64, access: u64) -> String {
    let (key, error) = proc.call("SetupDiOpenDevRegKey", &[set, data, scope, profile, kind, access]);
    if key != proc.invalid() {
        assert_eq!(proc.call("RegCloseKey", &[key]).0, 0);
    }
    format!("{} err={error:#x}", key_kind(proc, key))
}

/// RegQueryValueExW(key, name): the size query, then the data, as Qt
/// reads the EDID. (status, type, data)
fn query(proc: &mut Proc, key: u64, name: &str) -> (u64, u32, Vec<u8>) {
    let at = proc.text(0x2000, name, true);
    let (kind, size, buffer) = (proc.at(0x2100), proc.at(0x2108), proc.at(0x3000));
    let _ = proc.m.write_u32_at(size, 0);
    let (status, _) = proc.call("RegQueryValueExW", &[key, at, 0, kind, 0, size]);
    if status != 0 {
        return (status, 0, Vec::new());
    }
    let (status, _) = proc.call("RegQueryValueExW", &[key, at, 0, kind, buffer, size]);
    let got = proc.m.read_u32_at(size).unwrap();
    (status, proc.m.read_u32_at(kind).unwrap(), proc.m.read_bytes_at(buffer, got as usize).unwrap())
}

/// A REG_SZ's text.
fn text_of(data: &[u8]) -> String {
    let units: Vec<u16> = data.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// The value names the runner's key had (`KEY.value[N]=NAME ...`).
fn runner_names(proc: &Proc, key: &str) -> Vec<String> {
    (0..16).filter_map(|i| proc.line_opt(&format!("{key}.value[{i}]"))).map(|line| line.split(' ').next().unwrap().to_string()).collect()
}

#[test]
fn the_basic_display_drivers_keys_open_as_the_runners() {
    let (_root, procs) = procs("bd");
    for mut proc in procs {
        let (set, data) = open_device(&mut proc, gpu::INSTANCE_ID, 0x300);
        let global = DICS_FLAG_GLOBAL;
        for (key, scope, profile, kind, access) in [
            ("bd.both", global, 0, DIREG_BOTH, KEY_READ),
            ("bd.type0", global, 0, 0, KEY_READ),
            ("bd.type8", global, 0, 8, KEY_READ),
            ("bd.scope0", 0, 0, DIREG_DEV, KEY_READ),
            ("bd.scope_config", DICS_FLAG_CONFIGSPECIFIC, 0, DIREG_DEV, KEY_READ),
            ("bd.scope_config_drv", DICS_FLAG_CONFIGSPECIFIC, 0, DIREG_DRV, KEY_READ),
            ("bd.scope8", 8, 0, DIREG_DEV, KEY_READ),
            ("bd.profile1", global, 1, DIREG_DEV, KEY_READ),
            ("bd.sam0", global, 0, DIREG_DEV, 0),
        ] {
            assert_eq!(dev_reg_key(&mut proc, set, data, scope, profile, kind, access), proc.line(key), "{key}, 64-bit {}", proc.x64);
        }
        assert_eq!(dev_reg_key(&mut proc, set, 0, global, 0, DIREG_DEV, KEY_READ), proc.line("bd.nulldata"));
        let bad = proc.data(0x380, 0);
        let token = proc.m.read_ptr_at(data + 24).unwrap();
        let _ = proc.m.write_ptr_at(bad + 24, token);
        assert_eq!(dev_reg_key(&mut proc, set, bad, global, 0, DIREG_DEV, KEY_READ), proc.line("bd.cb0"));
        let invalid = proc.invalid();
        assert_eq!(dev_reg_key(&mut proc, invalid, data, global, 0, DIREG_DEV, KEY_READ), proc.line("bd.invalid_set"));
        let (_, other) = open_device(&mut proc, gpu::INSTANCE_ID, 0x400);
        assert_eq!(dev_reg_key(&mut proc, set, other, global, 0, DIREG_DEV, KEY_READ), proc.line("bd.other_sets"));

        // DIREG_DEV: `Device Parameters` under its Enum key.
        let (dev, error) = proc.call("SetupDiOpenDevRegKey", &[set, data, global, 0, DIREG_DEV, KEY_READ]);
        assert_eq!(format!("{} err={error:#x}", key_kind(&proc, dev)), proc.line("bd.dev"));
        assert!(proc.line("bd.dev.name_enum_prefix").ends_with("is_device_parameters=1"));
        assert!(key_path(dev).eq_ignore_ascii_case(r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Enum\ROOT\BasicDisplay\0000\Device Parameters"), "{}", key_path(dev));
        // DIREG_DRV: its driver key, the one SPDRP_DRIVER names, with the
        // values the runners' has.
        let (drv, error) = proc.call("SetupDiOpenDevRegKey", &[set, data, global, 0, DIREG_DRV, KEY_READ]);
        assert_eq!(format!("{} err={error:#x}", key_kind(&proc, drv)), proc.line("bd.drv"));
        let runner = proc.line("bd.drv.name");
        let class_part = runner.split(r"\Control\Class\").nth(1).unwrap();
        assert!(key_path(drv).ends_with(&format!(r"Control\Class\{class_part}")), "{} for {runner}", key_path(drv));
        let names = runner_names(&proc, "bd.drv");
        for (name, _, _) in crate::win32::registry::values(gpu::CLASS_KEY) {
            assert!(names.contains(&name), "{name} is a value the runners' driver key has");
        }
        let (status, kind, desc) = query(&mut proc, drv, "DriverDesc");
        assert_eq!((status, kind, text_of(&desc)), (0, 1, gpu::DISPLAY_DESCRIPTION.to_string()));
        for key in [dev, drv] {
            assert_eq!(proc.call("RegCloseKey", &[key]).0, 0);
        }
    }
}

#[test]
fn cm_open_devnode_key_opens_a_devices_keys_as_the_runners() {
    let (_root, procs) = procs("cm");
    for mut proc in procs {
        let out = proc.at(0x100);
        let cm = |proc: &mut Proc, devinst: u64, profile: u64, disposition: u64, flags: u64, nullout: bool| -> (String, u64) {
            let _ = proc.m.write_ptr_at(out, 0x1234);
            let (r, _) = proc.call("CM_Open_DevNode_Key", &[devinst, KEY_READ, profile, disposition, if nullout { 0 } else { out }, flags]);
            let key = proc.m.read_ptr_at(out).unwrap();
            let shown = match (nullout, key) {
                (true, _) => "null",
                (_, 0x1234) => "untouched",
                (_, 0) => "NULL",
                _ => "key",
            };
            if r == 0 && !nullout {
                assert_eq!(proc.call("RegCloseKey", &[key]).0, 0);
            }
            (format!("{r:#x} out={shown}"), key)
        };
        let display = u64::from(devnode::DISPLAY_DEVINST);
        let root = u64::from(devnode::ROOT_DEVINST);
        for (key, devinst, profile, disposition, flags) in [
            ("cm.bd.hw", display, 0, OPEN_EXISTING, 0),
            ("cm.bd.sw", display, 0, OPEN_EXISTING, CM_REGISTRY_SOFTWARE),
            ("cm.bd.sw_always", display, 0, OPEN_ALWAYS, CM_REGISTRY_SOFTWARE),
            ("cm.bd.user", display, 0, OPEN_EXISTING, 0x100),
            ("cm.bd.config", display, 0, OPEN_EXISTING, 0x200),
            ("cm.bd.flags8", display, 0, OPEN_EXISTING, 0x8),
            ("cm.bd.flags1000", display, 0, OPEN_EXISTING, 0x1000),
            ("cm.bd.disp2", display, 0, 2, CM_REGISTRY_SOFTWARE),
            ("cm.bd.profile1", display, 1, OPEN_EXISTING, CM_REGISTRY_SOFTWARE),
            ("cm.root.sw", root, 0, OPEN_EXISTING, CM_REGISTRY_SOFTWARE),
            ("cm.root.sw_always", root, 0, OPEN_ALWAYS, CM_REGISTRY_SOFTWARE),
            ("cm.dn0.sw", 0, 0, OPEN_EXISTING, CM_REGISTRY_SOFTWARE),
            ("cm.baddn.sw", 0x7FFF_FFF0, 0, OPEN_EXISTING, CM_REGISTRY_SOFTWARE),
        ] {
            assert_eq!(cm(&mut proc, devinst, profile, disposition, flags, false).0, proc.line(key), "{key}, 64-bit {}", proc.x64);
        }
        assert_eq!(cm(&mut proc, display, 0, OPEN_EXISTING, CM_REGISTRY_SOFTWARE, true).0, proc.line("cm.bd.nullout"));
        // The keys are SETUPAPI's: the hardware key `Device Parameters`,
        // the software key the driver key.
        assert!(proc.line("cm.bd.sw.name").ends_with(r"\Control\Class\{4d36e97d-e325-11ce-bfc1-08002be10318}\0022"));
        for (flags, end) in [(0, r"Enum\ROOT\BasicDisplay\0000\Device Parameters"), (CM_REGISTRY_SOFTWARE, r"Control\Class\{4d36e97d-e325-11ce-bfc1-08002be10318}\0022")] {
            let (r, _) = proc.call("CM_Open_DevNode_Key", &[display, KEY_READ, 0, OPEN_EXISTING, out, flags]);
            assert_eq!(r, 0);
            let key = proc.m.read_ptr_at(out).unwrap();
            assert!(key_path(key).ends_with(end), "{}", key_path(key));
            assert_eq!(proc.call("RegCloseKey", &[key]).0, 0);
        }

        // The root's hardware key is not there until OpenAlways makes it
        // (the x64 probe ran after the x86 one had made it), then both
        // functions open it; it never has a driver key.
        let before = Proc::with(false, X86, X64);
        let (got, _) = cm(&mut proc, root, 0, OPEN_EXISTING, 0, false);
        assert_eq!(got, before.line("cm.root.hw"));
        let (set, data) = open_device(&mut proc, "", 0x300);
        assert_eq!(dev_reg_key(&mut proc, set, data, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ), proc.line("first_run.root.dev"));
        assert_eq!(cm(&mut proc, root, 0, OPEN_ALWAYS, 0, false).0, proc.line("cm.root.hw_always"));
        assert_eq!(cm(&mut proc, root, 0, OPEN_EXISTING, 0, false).0, Proc::with(true, X86, X64).line("cm.root.hw"));
        assert_eq!(dev_reg_key(&mut proc, set, data, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ), proc.line("root.dev"));
        assert_eq!(dev_reg_key(&mut proc, set, data, DICS_FLAG_GLOBAL, 0, DIREG_DRV, KEY_READ), proc.line("root.drv"));
        crate::win32::registry::delete_key(r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Enum\HTREE");
    }
}

#[test]
fn libvpls_lookup_reaches_a_driver_key_through_cfgmgr32() {
    // libvpl (OBS Studio's QSV encoder) asks GetProcAddress for these
    // four and skips its lookup when one is missing; then lists the
    // display adapters by class, locates each and opens its driver key
    // for its driver store value. OTW's display device is a System-class
    // one (the runners' Basic Display Driver is too).
    let (_root, procs) = procs("vpl");
    for mut proc in procs {
        let len = proc.at(0x100);
        let class = proc.text(0x200, SYSTEM_CLASS, true);
        let flags = 0x200 | 0x100; // CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT
        let (r, _) = proc.call("CM_Get_Device_ID_List_SizeW", &[len, class, flags]);
        let n = u64::from(proc.m.read_u32_at(len).unwrap());
        assert_eq!(format!("{r:#x} len_gt1={}", (n > 1) as u8), proc.line("vpl.size"));
        let buffer = proc.at(0x1000);
        let (r, _) = proc.call("CM_Get_Device_ID_ListW", &[class, buffer, n, flags]);
        assert_eq!(format!("{r:#x}"), proc.line("vpl.list"));
        let first = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer));
        assert_eq!(first, devnode::LISTED_DISPLAY_ID);
        let dn = proc.at(0x120);
        let (r, _) = proc.call("CM_Locate_DevNodeW", &[dn, buffer, 0]);
        assert_eq!(format!("{r:#x}"), proc.line("vpl[0].locate"));
        let out = proc.at(0x128);
        let devinst = u64::from(proc.m.read_u32_at(dn).unwrap());
        let (r, _) = proc.call("CM_Open_DevNode_Key", &[devinst, KEY_READ, 0, OPEN_EXISTING, out, CM_REGISTRY_SOFTWARE]);
        assert_eq!(format!("{r:#x} out=key"), proc.line("vpl[0].sw"));
        let key = proc.m.read_ptr_at(out).unwrap();
        let (status, _, desc) = query(&mut proc, key, "DriverDesc");
        assert_eq!((status, text_of(&desc)), (0, gpu::DISPLAY_DESCRIPTION.to_string()));
        // No Intel driver store: the value it asks for is not there.
        assert_eq!(query(&mut proc, key, "DriverStorePathForVPL").0, 2);
        assert_eq!(proc.call("RegCloseKey", &[key]).0, 0);
    }
}

#[test]
fn an_empty_instance_id_opens_the_root() {
    let (_root, procs) = procs("root");
    for mut proc in procs {
        let size = proc.data_size();
        for (i, id) in ["", r"HTREE\ROOT\0", r"htree\root\0"].into_iter().enumerate() {
            let (set, _) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
            let at = proc.text(0x200, id, true);
            let data = proc.data(0x300, size);
            let (ok, error) = proc.call("SetupDiOpenDeviceInfoW", &[set, at, 0, 0, data]);
            let devices = proc.count_devices(set);
            assert_eq!(format!("{ok} err={error:#x} devices={devices}"), proc.line(&format!("root.open[{i}]")), "{id:?}");
            let class = proc.m.read_bytes_at(data + 4, 16).unwrap();
            let devinst = proc.m.read_u32_at(data + 20).unwrap();
            let class_text = if class == [0; 16] { "{00000000-0000-0000-0000-000000000000}" } else { "other" };
            assert_eq!(format!("{} class={class_text}", (devinst == devnode::ROOT_DEVINST) as u8), proc.line(&format!("root.open[{i}].devinst_is_dn")));
            if i == 0 {
                let (ok, error) = proc.call("SetupDiOpenDeviceInfoW", &[set, at, 0, 0, data]);
                assert_eq!(format!("{ok} err={error:#x} devices={}", proc.count_devices(set)), proc.line("root.again"));
                let (buffer, need) = (proc.at(0x1000), proc.at(0x108));
                let (ok, error) = proc.call("SetupDiGetDeviceInstanceIdW", &[set, data, buffer, 256, need]);
                let id = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer));
                assert_eq!(format!("{ok} err={error:#x} need={} id={id}", proc.m.read_u32_at(need).unwrap()), proc.line("root.instid"));
                // No properties at all.
                for (key, property) in [("desc", 0), ("hwid", 1), ("class", 7), ("classguid", 8), ("driver", 9), ("mfg", 11), ("service", 4)] {
                    let (ty, room) = (proc.at(0x120), proc.at(0x128));
                    let (ok, error) = proc.call("SetupDiGetDeviceRegistryPropertyW", &[set, data, property, ty, buffer, 2048, room]);
                    assert_eq!(format!("{ok} err={error:#x} type=0 size=0"), proc.line(&format!("root.prop.{key}")), "{key}");
                }
                // No interfaces.
                let class = proc.guid(0x140, "{5b45201d-f2f2-4f3b-85bb-30ff1f953599}");
                let interface = proc.data(0x400, size);
                let (ok, error) = proc.call("SetupDiEnumDeviceInterfaces", &[set, data, class, 0, interface]);
                assert_eq!(format!("{ok} err={error:#x}"), proc.line("root.enumif"));
                // No keys yet.
                assert_eq!(dev_reg_key(&mut proc, set, data, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ), proc.line("first_run.root.dev"));
                assert_eq!(dev_reg_key(&mut proc, set, data, DICS_FLAG_GLOBAL, 0, DIREG_DRV, KEY_READ), proc.line("root.drv"));
            }
        }
        // A set of a class: the root has none.
        let system = proc.guid(0x100, SYSTEM_CLASS);
        let (set, _) = proc.call("SetupDiCreateDeviceInfoList", &[system, 0]);
        let empty = proc.text(0x200, "", true);
        let data = proc.data(0x300, size);
        let (ok, error) = proc.call("SetupDiOpenDeviceInfoW", &[set, empty, 0, 0, data]);
        assert_eq!(format!("{ok} err={error:#x}"), proc.line("root.system_set"));
        // A NULL ID is the root too.
        let (set, _) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
        let (ok, error) = proc.call("SetupDiOpenDeviceInfoW", &[set, 0, 0, 0, data]);
        assert_eq!(format!("{ok} err={error:#x} devices={}", proc.count_devices(set)), proc.line("root.null_id"));
    }
}

/// A bucket as the probe prints counts.
fn bucket(n: u32) -> &'static str {
    match n {
        0 => "0",
        1 => "1",
        2 | 3 => "2-3",
        _ => "many",
    }
}

/// The probe's shape of an instance ID: enumerator, parts, the second
/// part's length, the third's fields.
fn id_shape(id: &str) -> String {
    let parts: Vec<&str> = id.split('\\').collect();
    let fields: Vec<String> = parts[2]
        .split('&')
        .map(|field| match field.strip_prefix("UID") {
            Some(rest) if !rest.is_empty() => format!("UID{}", rest.len()),
            _ => format!("h{}", field.len()),
        })
        .collect();
    format!("{} parts={} part2_len={} part3={}", parts[0], parts.len(), parts[1].len(), fields.join("&"))
}

#[test]
fn qt_finds_the_monitor_and_reads_its_edid() {
    let (_root, procs) = procs("qt");
    for mut proc in procs {
        proc.ctx.shared.borrow_mut().gui.screen = (1280, 800);
        let size = proc.data_size();
        let class = proc.guid(0x100, MONITOR_IF);
        // The sets of the monitor interface class, as Qt makes its own
        // (DIGCF_DEVICEINTERFACE) and with DIGCF_PRESENT.
        for (i, flags) in [DIGCF_DEVICEINTERFACE, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT].into_iter().enumerate() {
            let (set, error) = proc.call("SetupDiGetClassDevsW", &[class, 0, 0, flags]);
            assert_eq!(format!("set err={error:#x} devices={}", bucket(proc.count_devices(set))), proc.line(&format!("mon.set[{i}]")));
            let mut n = 0;
            let end = loop {
                let data = proc.data(0x800, size);
                let (ok, error) = proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, n, data]);
                if ok == 0 {
                    break error;
                }
                n += 1;
            };
            assert_eq!(format!("{} end={end}", bucket(n as u32)), proc.line(&format!("mon.set[{i}].interfaces")));
        }
        // The monitor by its class and its enumerator; its interface among
        // all classes'.
        let monitor_class = proc.guid(0x120, monitor::CLASS);
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[monitor_class, 0, 0, DIGCF_PRESENT]);
        assert_eq!(bucket(proc.count_devices(set)), proc.line("mon.class_present"));
        let display = proc.text(0x200, "DISPLAY", true);
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[0, display, 0, DIGCF_ALLCLASSES]);
        assert_eq!(format!("set devices={}", bucket(proc.count_devices(set))), proc.line("mon.enum_display"));
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[monitor_class, display, 0, DIGCF_PRESENT]);
        assert_eq!(format!("set devices={}", bucket(proc.count_devices(set))), proc.line("mon.enum_display_class"));
        let (all, _) = proc.call("SetupDiGetClassDevsW", &[0, 0, 0, DIGCF_ALLCLASSES | DIGCF_DEVICEINTERFACE | DIGCF_PRESENT]);
        let data = proc.data(0x800, size);
        assert_eq!(proc.call("SetupDiEnumDeviceInterfaces", &[all, 0, class, 0, data]), (1, 0));
        assert_eq!(proc.call("SetupDiEnumDeviceInterfaces", &[all, 0, class, 1, data]), (0, 259));
        assert_eq!(proc.line("mon.allclasses_interfaces"), "1");
        // CFGMGR32's lists of the class and the enumerator.
        let len = proc.at(0x140);
        for (key, filter, flags) in [("mon.cm_class", monitor::CLASS, 0x300), ("mon.cm_enum_display", "DISPLAY", 0x1)] {
            let at = proc.text(0x200, filter, true);
            let (r, _) = proc.call("CM_Get_Device_ID_List_SizeW", &[len, at, flags]);
            assert_eq!(format!("{r:#x} len_gt1={}", (proc.m.read_u32_at(len).unwrap() > 1) as u8), proc.line(key), "{key}");
        }

        // Qt's walk: the interface, the detail's two calls, the device.
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[class, 0, 0, DIGCF_DEVICEINTERFACE]);
        let interface = proc.data(0x300, size);
        assert_eq!(proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, 0, interface]), (1, 0));
        assert_eq!(format!("{:#x}", proc.m.read_u32_at(interface + 20).unwrap()), proc.line("mon[0].flags"));
        let need = proc.at(0x380);
        let (ok, error) = proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, 0, 0, need, 0]);
        assert_eq!(format!("{ok} err={error}"), proc.line("mon[0].detail.query"));
        let needed = proc.m.read_u32_at(need).unwrap();
        let detail = proc.at(0x1000);
        let _ = proc.m.write_u32_at(detail, if proc.x64 { 8 } else { 6 });
        let device = proc.data(0x400, size);
        assert_eq!(proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, detail, u64::from(needed), 0, device]), (1, 0));
        let path = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), detail + 4));
        let buffer = proc.at(0x1800);
        assert_eq!(proc.call("SetupDiGetDeviceInstanceIdW", &[set, device, buffer, 256, 0]).0, 1);
        let id = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer));
        // The shape of the runners' ID, its UID's digits aside.
        let runner = proc.line("mon[0].enum");
        let shape = id_shape(&id);
        assert_eq!(shape.split("UID").next(), runner.split("UID").next(), "{id}");
        let want = format!(r"\\?\{}#{MONITOR_IF}", id.replace('\\', "#")).to_lowercase();
        let rule = format!("{} path_lower={} need_rule={}", (path == want) as u8, path.eq_ignore_ascii_case(&want) as u8, (needed as usize == 4 + 2 * (path.len() + 1)) as u8);
        assert_eq!(rule, proc.line("mon[0].path_rule"));
        let class_of = proc.m.read_bytes_at(device + 4, 16).unwrap();
        assert_eq!(class_of, guid_bytes(&proc.line("mon[0].class").to_lowercase()));

        // Its properties: the inbox driver's.
        let (ty, room) = (proc.at(0x120), proc.at(0x128));
        for (key, property) in [("desc", 0), ("class", 7), ("classguid", 8), ("mfg", 11), ("service", 4), ("driver", 9), ("compat", 2), ("enumerator", 0x16)] {
            let (ok, error) = proc.call("SetupDiGetDeviceRegistryPropertyW", &[set, device, property, ty, buffer, 2048, room]);
            let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer));
            let got = format!("{ok} err={error:#x} type={} size={} text={text}", proc.m.read_u32_at(ty).unwrap(), proc.m.read_u32_at(room).unwrap());
            assert_eq!(got, proc.line(&format!("mon.prop.{key}")), "{key}, 64-bit {}", proc.x64);
        }
        let (ok, error) = proc.call("SetupDiGetDeviceRegistryPropertyW", &[set, device, 1, ty, buffer, 2048, room]);
        assert_eq!((ok, error, proc.m.read_u32_at(ty)), (1, 0, Some(7)));
        let hardware = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), buffer));
        let (prefix, rest) = hardware.split_once('\\').unwrap();
        assert_eq!(format!("{prefix} rest_len={}", rest.len()), proc.line("mon.hwid[0].prefix"));
        // (The 2022 runner's monitor had no friendly name; the 2025 one's
        // had: OTW's has none.)
        assert_eq!(proc.call("SetupDiGetDeviceRegistryPropertyW", &[set, device, 0xC, ty, buffer, 2048, room]), (0, 13));

        // DIREG_DEV: `Device Parameters`, its one value the EDID, as Qt
        // reads it (the size, then the data).
        let (dev, error) = proc.call("SetupDiOpenDevRegKey", &[set, device, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ]);
        assert_eq!(format!("{} err={error:#x}", key_kind(&proc, dev)), proc.line("mon.dev"));
        assert!(proc.line("mon.dev.name_enum_prefix").ends_with("is_device_parameters=1"));
        assert_eq!(key_path(dev), format!(r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Enum\{}\Device Parameters", monitor::LISTED_ID));
        let (status, kind, edid) = query(&mut proc, dev, "EDID");
        assert_eq!(format!("{status} type={kind} size={}", edid.len()), proc.line("mon.dev.edid.query"));
        let values = crate::win32::registry::values(&key_path(dev));
        assert_eq!(values.len().to_string(), proc.line("mon.dev.subkeys").rsplit('=').next().unwrap());
        let header = edid[..8] == [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0];
        let checksum = edid.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) == 0;
        let facts = format!("{status} header={} checksum0={} version={}.{} extensions={} digital={}", header as u8, checksum as u8, edid[18], edid[19], edid[126], edid[20] >> 7);
        assert_eq!(facts, proc.line("mon.dev.edid"));
        // OTW's own: the mode on the screen as its preferred timing.
        assert_eq!(edid, monitor::edid(1280, 800).to_vec());
        assert_eq!(proc.call("RegCloseKey", &[dev]).0, 0);

        // DIREG_DRV: the monitor class's driver key, with the inbox
        // driver's values.
        let (drv, error) = proc.call("SetupDiOpenDevRegKey", &[set, device, DICS_FLAG_GLOBAL, 0, DIREG_DRV, KEY_READ]);
        assert_eq!(format!("{} err={error:#x}", key_kind(&proc, drv)), proc.line("mon.drv"));
        assert!(proc.line("mon.drv.name").ends_with(&format!(r"\Control\Class\{}", monitor::DRIVER)));
        assert!(key_path(drv).ends_with(&format!(r"Control\Class\{}", monitor::DRIVER)));
        for name in ["DriverDesc", "ProviderName", "DriverDate", "InfPath", "InfSection", "MatchingDeviceId", "MaxResolution", "DPMS"] {
            let (status, kind, data) = query(&mut proc, drv, name);
            assert_eq!((status, kind), (0, 1), "{name}");
            assert_eq!(text_of(&data), proc.line(&format!("mon.drv.text.{name}")), "{name}");
        }
        let names = runner_names(&proc, "mon.drv");
        for (name, _, _) in crate::win32::registry::values(monitor::CLASS_KEY) {
            assert!(names.contains(&name), "{name} is a value the runners' driver key has");
        }
        assert_eq!(proc.call("RegCloseKey", &[drv]).0, 0);

        // CFGMGR32: the same device, its keys, its status; no child.
        let dn = proc.at(0x500);
        let id_at = proc.text(0x1800, &id, true);
        let (r, _) = proc.call("CM_Locate_DevNodeW", &[dn, id_at, 0]);
        assert_eq!(format!("{r:#x}"), proc.line("mon.cm.locate"));
        let devinst = u64::from(proc.m.read_u32_at(dn).unwrap());
        assert_eq!(Some(devinst as u32), proc.m.read_u32_at(device + 20));
        let out = proc.at(0x508);
        for (key, flags) in [("mon.cm.hw", 0), ("mon.cm.sw", CM_REGISTRY_SOFTWARE)] {
            let (r, _) = proc.call("CM_Open_DevNode_Key", &[devinst, KEY_READ, 0, OPEN_EXISTING, out, flags]);
            assert_eq!(format!("{r:#x} out=key"), proc.line(key));
            let key = proc.m.read_ptr_at(out).unwrap();
            if flags == 0 {
                assert_eq!(query(&mut proc, key, "EDID").2, edid);
            }
            assert_eq!(proc.call("RegCloseKey", &[key]).0, 0);
        }
        let (status, problem) = (proc.at(0x510), proc.at(0x514));
        let (r, _) = proc.call("CM_Get_DevNode_Status", &[status, problem, devinst, 0]);
        assert_eq!(format!("{r:#x} status={:#x} problem={}", proc.m.read_u32_at(status).unwrap(), proc.m.read_u32_at(problem).unwrap()), proc.line("mon.cm.status"));
        let (r, _) = proc.call("CM_Get_Child", &[out, devinst, 0]);
        assert_eq!(format!("{r:#x}"), proc.line("mon.cm.child"));
        // Its parent: the runners' is their Hyper-V screen's adapter, OTW's
        // the display device, whose screen it is.
        assert_eq!(proc.line("mon.cm.parent"), "0x0 parent_is_basicdisplay=0");
        assert_eq!(proc.call("CM_Get_Parent", &[out, devinst, 0]).0, 0);
        assert_eq!(proc.m.read_u32_at(out), Some(devnode::DISPLAY_DEVINST));
        // CFGMGR32 lists the interface in the registry's case.
        let (r, _) = proc.call("CM_Get_Device_Interface_List_SizeW", &[len, class, 0, 0]);
        assert_eq!(r, 0);
        let list = proc.at(0x4000);
        let room = u64::from(proc.m.read_u32_at(len).unwrap());
        let (r, _) = proc.call("CM_Get_Device_Interface_ListW", &[class, 0, list, room, 0]);
        assert_eq!(r, 0);
        let listed = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), list));
        assert_eq!(format!("{} same_case={}", listed.eq_ignore_ascii_case(&path) as u8, (listed == path) as u8), proc.line("mon.cm.iflist_same_icase"));

        // Opening the interface by its path: Qt's DIODI_NO_ADD on the set
        // that has it, an empty set with and without it, another flag.
        let at = proc.text(0x5000, &path, true);
        let opened = proc.data(0x600, size);
        let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[set, at, 1, opened]);
        let same = proc.m.read_ptr_at(opened + 24) == proc.m.read_ptr_at(interface + 24);
        let got = format!("{ok} err={error:#x} flags={:#x} devices={} same_reserved={}", proc.m.read_u32_at(opened + 20).unwrap(), bucket(proc.count_devices(set)), same as u8);
        assert_eq!(got, proc.line("mon.openif.noadd_in_set"));
        let (empty, _) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
        let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[empty, at, 1, opened]);
        assert_eq!(format!("{ok} err={error:#x} devices={}", proc.count_devices(empty)), proc.line("mon.openif.noadd_empty"));
        let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[empty, at, 0, opened]);
        assert_eq!(format!("{ok} err={error:#x} devices={}", proc.count_devices(empty)), proc.line("mon.openif.add_empty"));
        let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[empty, at, 2, opened]);
        assert_eq!(format!("{ok} err={error:#x}"), proc.line("mon.openif.flag2"));
        let (empty, _) = proc.call("SetupDiCreateDeviceInfoList", &[0, 0]);
        let basic = proc.text(0x5000, devnode::DISPLAY_INTERFACE_PATH, true);
        let (ok, error) = proc.call("SetupDiOpenDeviceInterfaceW", &[empty, basic, 1, opened]);
        assert_eq!(format!("{ok} err={error:#x} devices={}", proc.count_devices(empty)), proc.line("bd.openif.noadd_empty"));
    }
}

#[test]
fn the_monitors_edid_follows_the_mode_on_the_screen() {
    let (_root, procs) = procs("mode");
    for mut proc in procs {
        let (set, data) = open_device(&mut proc, monitor::INSTANCE_ID, 0x300);
        for screen in [(1024, 768), (1920, 1080)] {
            proc.ctx.shared.borrow_mut().gui.screen = screen;
            let (key, _) = proc.call("SetupDiOpenDevRegKey", &[set, data, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ]);
            let (_, _, edid) = query(&mut proc, key, "EDID");
            // The preferred timing's active pixels.
            let width = u32::from(edid[56]) | u32::from(edid[58] >> 4) << 8;
            let height = u32::from(edid[59]) | u32::from(edid[61] >> 4) << 8;
            assert_eq!((width, height), (screen.0 as u32, screen.1 as u32));
            assert_eq!(proc.call("RegCloseKey", &[key]).0, 0);
        }
    }
}

#[test]
fn otws_edid_is_a_valid_block_of_its_own() {
    for (width, height) in [(640, 480), (1024, 768), (2560, 1440), (3840, 2160), (7680, 4320)] {
        let e = monitor::edid(width, height);
        assert_eq!(e[..8], [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0]);
        assert_eq!(e.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)), 0, "{width}x{height}");
        // The manufacturer ID spells OTW; the product code is 1, the PnP
        // ID in the instance and hardware IDs.
        let id = u16::from_be_bytes([e[8], e[9]]);
        let letters: String = [10, 5, 0].iter().map(|shift| char::from(b'@' + ((id >> shift) & 0x1F) as u8)).collect();
        assert_eq!(format!("{letters}{:04X}", u16::from_le_bytes([e[10], e[11]])), "OTW0001");
        assert!(monitor::HARDWARE_ID.ends_with("OTW0001") && monitor::INSTANCE_ID.contains(r"\OTW0001\"));
        // EDID 1.4, digital, sRGB, no extension blocks.
        assert_eq!((e[18], e[19], e[20] >> 7, e[24] & 0x04, e[126]), (1, 4, 1, 4, 0));
        assert_eq!(e[25..35], [0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54], "sRGB, computed");
        // The size in centimetres at 96 DPI; the mode (up to the 12 bits
        // a timing holds), its clock non-zero.
        let mm = |pixels: u32| crate::win32::gdi::screen_mm(pixels as i32) as u32;
        assert_eq!((u32::from(e[21]), u32::from(e[22])), (mm(width).div_ceil(10), mm(height).div_ceil(10)));
        let h = u32::from(e[56]) | u32::from(e[58] >> 4) << 8;
        let v = u32::from(e[59]) | u32::from(e[61] >> 4) << 8;
        assert_eq!((h, v), (width.min(4095), height.min(4095)));
        assert_ne!(u16::from_le_bytes([e[54], e[55]]), 0);
        // The name descriptor.
        assert_eq!(e[72..77], [0, 0, 0, 0xFC, 0]);
        assert_eq!(&e[77..90], b"OTW Display\n ");
    }
}

#[test]
fn the_new_functions_are_there_for_get_proc_address() {
    // libvpl skips its whole lookup when GetProcAddress finds no
    // CM_Open_DevNode_Key; Qt 6's qwindows.dll imports
    // SetupDiOpenDevRegKey.
    for (dll, name, count) in [("CFGMGR32.dll", "CM_Open_DevNode_Key", 6), ("SETUPAPI.dll", "SetupDiOpenDevRegKey", 6)] {
        let ctx = crate::win32::ApiContext::default();
        let import = crate::kernel::pe::ImportName::ByName(name.into());
        assert_eq!(crate::kernel::syscall::SystemCalls::arg_count(&ctx, dll, &import), Some(count), "{name}");
    }
    assert_eq!(gpu::guid_bytes(SYSTEM_CLASS), gpu::class_guid());
}
