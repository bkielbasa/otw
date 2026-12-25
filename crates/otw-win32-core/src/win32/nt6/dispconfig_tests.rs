//! The display configuration and EnumDisplayDevices against what the
//! Windows runners answered (#2159, #2160, scripts/windows-oracle/
//! disp2159.c): each test replays the probe's calls through the
//! subsystem's entry point, as a 32-bit and as a 64-bit program (whose
//! structures and names are above 4 GiB), and compares the results with
//! the probe's lines in `testdata/disp2159.txt` (the runners' x86 and x64
//! lines were the same). What the runners' Hyper-V screen has of its own
//! (its timings' placeholders, its target id, its adapter's names) is
//! compared as a shape, OTW's own values on their own. Qt 6's monitor
//! lookup and Chromium's colour query run as those programs make them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::devinfo_tests::Proc;
use crate::win32::{devnode, gpu, monitor, GuestMemoryAt};

const LINES: &str = include_str!("../testdata/disp2159.txt");

const MONITOR_IF: &str = "{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
const DISPLAY_IF: &str = "{5b45201d-f2f2-4f3b-85bb-30ff1f953599}";
const DIGCF_PRESENT: u64 = 0x2;
const DIGCF_DEVICEINTERFACE: u64 = 0x10;
const DIODI_NO_ADD: u64 = 1;
const KEY_READ: u64 = 0x2_0019;

/// A path's adapter, source id and target id: the probe asks each of its
/// calls for the ones QueryDisplayConfig gave, and so do the tests.
type Path = (u64, u32, u32);

/// The runners' adapter's name, which OTW's Basic Display Driver's
/// stands for in their lines.
const RUNNER_ADAPTER: &str = "Microsoft Hyper-V Video";

/// A process of each kind, on a drive of its own (the monitor's keys
/// are in its registry), its screen 1280 x 800.
fn procs(tag: &str) -> (std::path::PathBuf, [Proc; 2]) {
    let root = crate::win32::crt::TestDir::drive(&format!("disp2159-{tag}")).kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    let procs = [Proc::with(false, LINES, LINES), Proc::with(true, LINES, LINES)];
    for proc in &procs {
        proc.ctx.shared.borrow_mut().gui.screen = (1280, 800);
    }
    (root, procs)
}

/// The value of `key=` in a line of the probe's format.
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    line.split(' ').find_map(|token| token.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v)).unwrap_or_else(|| panic!("no {key} in {line}"))
}

/// A line with the values of `keys` left out (`key=*`).
fn mask(line: &str, keys: &[&str]) -> String {
    line.split(' ')
        .map(|token| match token.split_once('=') {
            Some((k, _)) if keys.contains(&k) => format!("{k}=*"),
            _ => token.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// How far a call wrote into `len` bytes at `at` filled with 0xCC.
fn written_end(proc: &mut Proc, at: u64, len: usize) -> usize {
    let bytes = proc.m.read_bytes_at(at, len).unwrap();
    bytes.iter().rposition(|&b| b != 0xCC).map_or(0, |i| i + 1)
}

fn fill(proc: &mut Proc, at: u64, len: usize) {
    let _ = proc.m.write_bytes_at(at, &vec![0xCC; len]);
}

fn u32_at(proc: &mut Proc, at: u64) -> u32 {
    proc.m.read_u32_at(at).unwrap()
}

fn wide_at(proc: &mut Proc, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(proc.m.as_mut(), at))
}

/// The probe's `shape`: upper letters A, lower a, digits 9.
fn shape(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii_uppercase() { 'A' } else if c.is_ascii_lowercase() { 'a' } else if c.is_ascii_digit() { '9' } else { c }).collect()
}

/// A device ID's or interface path's shape with what is the monitor's
/// own left out: its PnP ID (the second part) and the lengths of the
/// runs of digits and lower-case hex (the instance's hash and UID).
fn normalized(shape: &str) -> String {
    let sep = if shape.starts_with(r"\\?\") { '#' } else { '\\' };
    let mut parts: Vec<String> = shape.split(sep).map(String::from).collect();
    if parts.len() > 1 {
        parts[1] = "PNPID".into();
    }
    let mut out = String::new();
    for c in parts.join(&sep.to_string()).chars() {
        if matches!(c, '9' | 'a') {
            if !out.ends_with('x') {
                out.push('x');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The probe's `ends`: up to the first `sep` after four characters, and
/// from the last.
fn ends(text: &str, sep: char) -> String {
    let first = text[4..].find(sep).map_or(text.len(), |i| i + 4);
    let last = text.rfind(sep).map_or("", |i| &text[i..]);
    format!("{}...{last}", &text[..first])
}

/// QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)'s first path.
fn active_path(proc: &mut Proc) -> Path {
    let (counts, paths, modes) = (proc.at(0x100), proc.at(0x1000), proc.at(0x2000));
    let _ = proc.m.write_u32_at(counts, 64);
    let _ = proc.m.write_u32_at(counts + 4, 128);
    assert_eq!(proc.call("QueryDisplayConfig", &[2, counts, paths, counts + 4, modes, 0]).0, 0);
    let luid = proc.m.read_u64_at(paths).unwrap();
    (luid, u32_at(proc, paths + 8), u32_at(proc, paths + 28))
}

/// DisplayConfigGetDeviceInfo of a header in a packet of 1 KiB of 0xCC at
/// `at` (0 left as it is).
fn get(proc: &mut Proc, at: u64, kind: u32, size: u32, adapter: u64, id: u32, cc: bool) -> u64 {
    if cc {
        fill(proc, at, 1024);
    }
    let _ = proc.m.write_u32_at(at, kind);
    let _ = proc.m.write_u32_at(at + 4, size);
    let _ = proc.m.write_bytes_at(at + 8, &adapter.to_le_bytes());
    let _ = proc.m.write_u32_at(at + 16, id);
    proc.call("DisplayConfigGetDeviceInfo", &[at]).0
}

#[test]
fn the_structures_are_windows_size_for_both_widths() {
    let (_root, procs) = procs("sizes");
    for proc in procs {
        let line = proc.line("sizeof.PATH_INFO");
        let sizes = format!("{} sizeof.MODE_INFO={} sizeof.PATH_SOURCE=20 sizeof.PATH_TARGET=48 sizeof.TARGET_NAME={} sizeof.SOURCE_NAME={} sizeof.ADAPTER_NAME={} sizeof.PREFERRED={} sizeof.ACI={} sizeof.SDR={} sizeof.BASE={}",
            PATH_INFO, MODE_INFO, get_size(GET_TARGET_NAME).unwrap(), get_size(GET_SOURCE_NAME).unwrap(), get_size(GET_ADAPTER_NAME).unwrap(), get_size(GET_TARGET_PREFERRED_MODE).unwrap(),
            get_size(GET_ADVANCED_COLOR_INFO).unwrap(), get_size(GET_SDR_WHITE_LEVEL).unwrap(), get_size(GET_TARGET_BASE_TYPE).unwrap());
        assert_eq!(sizes, line);
        assert_eq!(format!("{DISPLAY_DEVICEW} sizeof.DISPLAY_DEVICEA={DISPLAY_DEVICEA}"), proc.line("sizeof.DISPLAY_DEVICEW"));
        // The path's parts: source 20 bytes, target 48, the flags last.
        assert_eq!(20 + 48 + 4, PATH_INFO);
        assert_eq!(get_size(GET_SUPPORT_VIRTUAL_RESOLUTION), Some(24));
    }
}

#[test]
fn buffer_sizes_check_their_flags_as_the_runners() {
    let (_root, procs) = procs("sizes2");
    for mut proc in procs {
        let (paths, modes) = (proc.at(0x100), proc.at(0x104));
        for flags in [0u32, 1, 2, 4, 3, 8, 0x10, 0x12, 0x11, 0x14, 0x20, 0x22, 0x40, 0x42, 0x52, 0x80, 0x100, 0x200, 0x1000, 0x8000_0002] {
            let _ = proc.m.write_u32_at(paths, 0xCCCC);
            let _ = proc.m.write_u32_at(modes, 0xCCCC);
            let (r, error) = proc.call("GetDisplayConfigBufferSizes", &[u64::from(flags), paths, modes]);
            let _ = error;
            let got = format!("{r} paths={} modes={}", u32_at(&mut proc, paths), u32_at(&mut proc, modes));
            assert_eq!(got, proc.line(&format!("gdcbs.{flags:#x}")), "{flags:#x}, 64-bit {}", proc.x64);
        }
        assert_eq!(proc.call("GetDisplayConfigBufferSizes", &[2, 0, modes]).0.to_string(), proc.line("gdcbs.nullpaths"));
        let _ = proc.m.write_u32_at(paths, 0xCCCC);
        let r = proc.call("GetDisplayConfigBufferSizes", &[2, paths, 0]).0;
        assert_eq!(format!("{r} paths={}", u32_at(&mut proc, paths)), proc.line("gdcbs.nullmodes"));
    }
}

/// The probe's lines of a query's paths and modes, at `paths` and `modes`.
fn describe(proc: &mut Proc, tag: &str, (paths, np): (u64, u32), (modes, nm): (u64, u32)) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let first = proc.m.read_u64_at(paths).unwrap();
    for i in 0..u64::from(np) {
        let p = paths + i * PATH_INFO;
        let v: Vec<u32> = (0..18).map(|k| u32_at(proc, p + 4 * k)).collect();
        let value = format!(
            "{:#x} src.adapter_high={} src.adapter_low_nonzero={} src.adapter_eq_tgt={} src.id={} src.modeidx={:#x} src.status={:#x} tgt.id={:#x} tgt.modeidx={:#x} tgt.tech={} tgt.rot={} tgt.scaling={} tgt.refresh={}/{} tgt.scan={} tgt.available={} tgt.status={:#x}",
            v[17], v[1] as i32, (v[0] != 0) as u8, (v[0..2] == v[5..7]) as u8, v[2], v[3], v[4], v[7], v[8], v[9] as i32, v[10], v[11], v[12], v[13], v[14], v[15], v[16]
        );
        out.push((format!("{tag}.path{i}.flags"), value));
    }
    for i in 0..u64::from(nm) {
        let m = modes + i * MODE_INFO;
        let v: Vec<u32> = (0..16).map(|k| u32_at(proc, m + 4 * k)).collect();
        let same = (proc.m.read_u64_at(m + 8).unwrap() == first) as u8;
        let value = match v[0] {
            1 => format!("1 id={:#x} adapter_same={same} w={} h={} fmt={} pos={},{}", v[1], v[4], v[5], v[6], v[7] as i32, v[8] as i32),
            2 => format!(
                "2 id={:#x} adapter_same={same} pixelrate={} hsync={}/{} vsync={}/{} active={}x{} total={}x{} std={:#x} scan={}",
                v[1], u64::from(v[4]) | u64::from(v[5]) << 32, v[6], v[7], v[8], v[9], v[10], v[11], v[12], v[13], v[14], v[15]
            ),
            kind => format!("{kind}"),
        };
        out.push((format!("{tag}.mode{i}.type"), value));
    }
    out
}

/// What the runners' Hyper-V screen has of its own in the lines.
const SCREEN_OWN: &[&str] = &["tgt.id", "tgt.refresh", "id", "pixelrate", "hsync", "vsync", "active", "total", "w", "h"];

#[test]
fn query_display_config_gives_one_active_path_as_the_runners() {
    let (_root, procs) = procs("query");
    for mut proc in procs {
        let (counts, paths, modes, topology) = (proc.at(0x100), proc.at(0x1000), proc.at(0x2000), proc.at(0x108));
        for flags in [2u32, 1, 0x12, 0x11, 0x52, 0x22] {
            fill(&mut proc, paths, 4 * PATH_INFO as usize);
            fill(&mut proc, modes, 8 * MODE_INFO as usize);
            let _ = proc.m.write_u32_at(counts, 64);
            let _ = proc.m.write_u32_at(counts + 4, 128);
            let (r, error) = proc.call("QueryDisplayConfig", &[u64::from(flags), counts, paths, counts + 4, modes, 0]);
            let _ = error;
            assert_eq!(r, 0);
            let (np, nm) = (u32_at(&mut proc, counts), u32_at(&mut proc, counts + 4));
            let after = |proc: &mut Proc, at: u64| (proc.m.read_bytes_at(at, 1).unwrap()[0] == 0xCC) as u8;
            let (pa, ma) = (after(&mut proc, paths + u64::from(np) * PATH_INFO), after(&mut proc, modes + u64::from(nm) * MODE_INFO));
            let tag = format!("qdc.{flags:#x}");
            assert_eq!(format!("{r} paths={np} modes={nm} path_after_end_untouched={pa} mode_after_end_untouched={ma}"), proc.line(&tag));
            assert_eq!(format!("{np} available={np}"), proc.line(&format!("{tag}.active")));
            for (key, value) in describe(&mut proc, &tag, (paths, np), (modes, nm)) {
                assert_eq!(mask(&value, SCREEN_OWN), mask(&proc.line(&key), SCREEN_OWN), "{key}, 64-bit {}", proc.x64);
            }
        }
        // The adapter's LUID: the same again, DXGI's display adapter's.
        let first = active_path(&mut proc);
        assert_eq!(active_path(&mut proc), first);
        assert_eq!(proc.line("qdc.again"), "0 luid_same=1");
        assert_eq!(first, (gpu::DISPLAY_LUID, 0, TARGET_ID));

        // The database: its topology, its scaling, no total size.
        let _ = proc.m.write_u32_at(counts, 64);
        let _ = proc.m.write_u32_at(counts + 4, 128);
        let _ = proc.m.write_u32_at(topology, 0xCC);
        let r = proc.call("QueryDisplayConfig", &[4, counts, paths, counts + 4, modes, topology]).0;
        let (np, nm) = (u32_at(&mut proc, counts), u32_at(&mut proc, counts + 4));
        assert_eq!(format!("{r} paths={np} modes={nm} topology={:#x}", u32_at(&mut proc, topology)), proc.line("qdc.db"));
        for (key, value) in describe(&mut proc, "qdc.db", (paths, np), (modes, nm)) {
            let line = proc.line(&key);
            assert_eq!(mask(&value, SCREEN_OWN), mask(&line, SCREEN_OWN), "{key}");
            if line.starts_with("2 ") {
                assert_eq!(field(&value, "total"), "0x0");
            }
        }
        // Bad flags, topologies and counts.
        let query = |proc: &mut Proc, flags: u64, room: (u32, u32), arrays: (bool, bool, bool), topo: u64| {
            let _ = proc.m.write_u32_at(counts, room.0);
            let _ = proc.m.write_u32_at(counts + 4, room.1);
            let (r, _) = proc.call("QueryDisplayConfig", &[flags, if arrays.2 { counts } else { 0 }, if arrays.0 { paths } else { 0 }, counts + 4, if arrays.1 { modes } else { 0 }, topo]);
            (r, u32_at(proc, counts), u32_at(proc, counts + 4))
        };
        let all = (true, true, true);
        for (key, flags, topo) in [("qdc.db_nulltopo", 4, 0), ("qdc.active_topo", 2, topology), ("qdc.db_active", 6, topology), ("qdc.flags0", 0, 0), ("qdc.flags3", 3, 0), ("qdc.flags_high", 0x8000_0002, 0)] {
            let _ = proc.m.write_u32_at(topology, 0xCC);
            let r = query(&mut proc, flags, (64, 128), all, topo).0;
            let got = if key == "qdc.active_topo" { format!("{r} topology={:#x}", u32_at(&mut proc, topology)) } else { r.to_string() };
            assert_eq!(got, proc.line(key), "{key}");
        }
        fill(&mut proc, paths, 8);
        let (r, np, nm) = query(&mut proc, 2, (0, 128), all, 0);
        let touched = (proc.m.read_bytes_at(paths, 1).unwrap()[0] != 0xCC) as u8;
        assert_eq!(format!("{r} paths={np} modes={nm} touched={touched}"), proc.line("qdc.paths0"));
        for (key, room) in [("qdc.modes1", (64, 1)), ("qdc.modes0", (64, 0))] {
            let (r, np, nm) = query(&mut proc, 2, room, all, 0);
            assert_eq!(format!("{r} paths={np} modes={nm}"), proc.line(key), "{key}");
        }
        assert_eq!(query(&mut proc, 2, (64, 128), (false, true, true), 0).0.to_string(), proc.line("qdc.nullpaths"));
        assert_eq!(query(&mut proc, 2, (64, 128), (true, false, true), 0).0.to_string(), proc.line("qdc.nullmodes"));
        // (Windows faults on a NULL count; OTW refuses it.)
        assert_eq!(query(&mut proc, 2, (64, 128), (true, true, false), 0).0, 87);
    }
}

#[test]
fn the_modes_are_the_screen_s_with_the_edid_s_timing() {
    let (_root, procs) = procs("modes");
    for mut proc in procs {
        proc.ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let (counts, paths, modes) = (proc.at(0x100), proc.at(0x1000), proc.at(0x2000));
        let _ = proc.m.write_u32_at(counts, 1);
        let _ = proc.m.write_u32_at(counts + 4, 2);
        assert_eq!(proc.call("QueryDisplayConfig", &[2, counts, paths, counts + 4, modes, 0]).0, 0);
        let lines = describe(&mut proc, "q", (paths, 1), (modes, 2));
        // The EDID's preferred timing: 1024 + 160 by 768 + 30, at 60 Hz.
        let rate = 1184u64 * 798 * 60;
        assert_eq!(field(&lines[0].1, "tgt.refresh"), format!("{rate}/{}", 1184 * 798));
        assert_eq!(lines[1].1, format!("2 id={TARGET_ID:#x} adapter_same=1 pixelrate={rate} hsync={rate}/1184 vsync={rate}/{} active=1024x768 total=1184x798 std=0xff scan=1", 1184 * 798));
        assert_eq!(lines[2].1, "1 id=0x0 adapter_same=1 w=1024 h=768 fmt=4 pos=0,0");
        let edid = monitor::edid(1024, 768);
        let timing = &edid[54..72];
        let h_active = u32::from(timing[2]) | u32::from(timing[4] >> 4) << 8;
        let h_blank = u32::from(timing[3]) | u32::from(timing[4] & 0xF) << 8;
        let v_active = u32::from(timing[5]) | u32::from(timing[7] >> 4) << 8;
        let v_blank = u32::from(timing[6]) | u32::from(timing[7] & 0xF) << 8;
        assert_eq!((h_active + h_blank, v_active + v_blank), (1184, 798));
        // The preferred mode is the same.
        let packet = proc.at(0x4000);
        assert_eq!(get(&mut proc, packet, GET_TARGET_PREFERRED_MODE, 80, gpu::DISPLAY_LUID, TARGET_ID, true), 0);
        assert_eq!((u32_at(&mut proc, packet + 20), u32_at(&mut proc, packet + 24)), (1024, 768));
        assert_eq!(proc.m.read_bytes_at(packet + 32, 48).unwrap(), signal_info(adapter::Mode::new(1024, 768), true).to_vec());
    }
}

#[test]
fn device_info_answers_and_refuses_as_the_runners() {
    let (_root, procs) = procs("info");
    for mut proc in procs {
        let (a, sid, tid) = active_path(&mut proc);
        let bad = a + 0x777;
        let packet = proc.at(0x4000);
        // The source.
        let r = get(&mut proc, packet, GET_SOURCE_NAME, 84, a, sid, true);
        let name = wide_at(&mut proc, packet + 20);
        let end = written_end(&mut proc, packet, 1024);
        let got = format!("{r} name={name} written_end={end} header_after={},{}", u32_at(&mut proc, packet), u32_at(&mut proc, packet + 4));
        assert_eq!(got, proc.line("di.source"));
        for (key, size, adapter, id) in [("di.source_badid", 84, a, sid + 7), ("di.source_badadapter", 84, bad, sid), ("di.source_small", 83, a, sid), ("di.source_big", 88, a, sid), ("di.source_size0", 0, a, sid), ("di.source_with_target_id", 84, a, tid)] {
            assert_eq!(get(&mut proc, packet, GET_SOURCE_NAME, size, adapter, id, true).to_string(), proc.line(key), "{key}");
        }
        // The target: the EDID's name and IDs, the monitor's path.
        let r = get(&mut proc, packet, GET_TARGET_NAME, 420, a, tid, true);
        let edid = monitor::edid(1280, 800);
        let mfg = proc.m.read_bytes_at(packet + 28, 2).unwrap();
        let product = proc.m.read_bytes_at(packet + 30, 2).unwrap();
        let friendly = wide_at(&mut proc, packet + 36);
        let path = wide_at(&mut proc, packet + 164);
        let got = format!(
            "{r} flags={:#x} tech={} mfg_eq_edid_le={} mfg_eq_edid_be={} product_eq_edid={} connector={} name_len={} name_is_edid={} path={} path_is_setup={} path_is_setup_icase={} written_end={}",
            u32_at(&mut proc, packet + 20),
            u32_at(&mut proc, packet + 24) as i32,
            (mfg == edid[8..10]) as u8,
            (mfg == [edid[9], edid[8]]) as u8,
            (product == edid[10..12]) as u8,
            u32_at(&mut proc, packet + 32),
            friendly.len(),
            (friendly == monitor::NAME) as u8,
            ends(&path, '#'),
            (path == monitor::INTERFACE_PATH) as u8,
            path.eq_ignore_ascii_case(monitor::INTERFACE_PATH) as u8,
            written_end(&mut proc, packet, 1024)
        );
        assert_eq!(mask(&got, &["name_len"]), mask(&proc.line("di.target"), &["name_len"]));
        assert_eq!(normalized(&shape(&path)), normalized(&proc.line("di.target.path_shape")));
        assert_eq!(path, monitor::LISTED_INTERFACE_PATH);
        for (key, size, adapter, id) in [("di.target_with_source_id", 420, a, sid), ("di.target_badadapter", 420, bad, tid), ("di.target_small", 418, a, tid)] {
            assert_eq!(get(&mut proc, packet, GET_TARGET_NAME, size, adapter, id, true).to_string(), proc.line(key), "{key}");
        }
        // The adapter: the display adapter interface's path, any id.
        let r = get(&mut proc, packet, GET_ADAPTER_NAME, 276, a, 0, true);
        let adapter_path = wide_at(&mut proc, packet + 20);
        let matched = if adapter_path.eq_ignore_ascii_case(devnode::DISPLAY_INTERFACE_PATH) { 0 } else { -1 };
        let got = format!("{r} match={matched} exact={} path=*", (adapter_path == devnode::DISPLAY_INTERFACE_PATH) as u8);
        assert_eq!(got, mask(&proc.line("di.adapter"), &["path"]));
        assert_eq!(adapter_path, devnode::LISTED_DISPLAY_INTERFACE_PATH);
        assert_eq!(get(&mut proc, packet, GET_ADAPTER_NAME, 276, a, 12345, true).to_string(), proc.line("di.adapter_anyid"));
        assert_eq!(get(&mut proc, packet, GET_ADAPTER_NAME, 276, bad, 0, true).to_string(), proc.line("di.adapter_badadapter"));
        // The preferred mode, the colour, the white level, the base type.
        let r = get(&mut proc, packet, GET_TARGET_PREFERRED_MODE, 80, a, tid, true);
        assert!(proc.line("di.preferred").starts_with(&format!("{r} w=")));
        let r = get(&mut proc, packet, GET_ADVANCED_COLOR_INFO, 32, a, tid, true);
        let got = format!("{r} value={:#x} encoding={} bpc={} written_end={}", u32_at(&mut proc, packet + 20), u32_at(&mut proc, packet + 24), u32_at(&mut proc, packet + 28), written_end(&mut proc, packet, 1024));
        assert_eq!(got, proc.line("di.aci"));
        assert_eq!(get(&mut proc, packet, GET_ADVANCED_COLOR_INFO, 32, a, sid, true).to_string(), proc.line("di.aci_source_id"));
        let r = get(&mut proc, packet, GET_SDR_WHITE_LEVEL, 24, a, tid, true);
        assert_eq!(format!("{r} level={}", u32_at(&mut proc, packet + 20)), proc.line("di.sdr"));
        let r = get(&mut proc, packet, GET_TARGET_BASE_TYPE, 24, a, tid, true);
        assert_eq!(format!("{r} tech={}", u32_at(&mut proc, packet + 20) as i32), proc.line("di.base"));
        let r = get(&mut proc, packet, GET_SUPPORT_VIRTUAL_RESOLUTION, 24, a, tid, true);
        assert_eq!(format!("{r} value={:#x} size=24", u32_at(&mut proc, packet + 20)), proc.line("di.virtres"));
        // Every type with a packet of 1 KiB and of the header alone.
        for kind in 0..=20u32 {
            let _ = proc.m.write_bytes_at(packet, &[0; 1024]);
            let big = get(&mut proc, packet, kind, 1024, a, tid, false);
            let header = get(&mut proc, packet, kind, 20, a, tid, false);
            assert_eq!(format!("{big} header_only={header}"), proc.line(&format!("di.type{kind}")), "type {kind}");
        }
        assert_eq!(get(&mut proc, packet, u32::MAX, 64, a, tid, false).to_string(), proc.line("di.type_max"));
        assert_eq!(proc.call("DisplayConfigGetDeviceInfo", &[0]).0.to_string(), proc.line("di.null"));

        // DisplayConfigSetDeviceInfo: nothing to change.
        let set = |proc: &mut Proc, kind: u32, size: u32, adapter: u64, value: u32| {
            let _ = proc.m.write_bytes_at(packet, &[0; 1024]);
            let _ = proc.m.write_u32_at(packet, kind);
            let _ = proc.m.write_u32_at(packet + 4, size);
            let _ = proc.m.write_bytes_at(packet + 8, &adapter.to_le_bytes());
            let _ = proc.m.write_u32_at(packet + 16, tid);
            let _ = proc.m.write_u32_at(packet + 20, value);
            proc.call("DisplayConfigSetDeviceInfo", &[packet]).0.to_string()
        };
        for kind in 0..=20u32 {
            assert_eq!(set(&mut proc, kind, 1024, a, 0), proc.line(&format!("dset.type{kind}")), "type {kind}");
        }
        assert_eq!(format!("{} size=24", set(&mut proc, SET_ADVANCED_COLOR_STATE, 24, a, 0)), proc.line("dset.aci_off"));
        assert_eq!(set(&mut proc, SET_ADVANCED_COLOR_STATE, 24, a, 1), proc.line("dset.aci_on"));
        assert_eq!(set(&mut proc, SET_ADVANCED_COLOR_STATE, 28, a, 0), proc.line("dset.aci_big"));
        assert_eq!(set(&mut proc, SET_ADVANCED_COLOR_STATE, 24, bad, 0), proc.line("dset.aci_badadapter"));
        assert_eq!(format!("{} size=24", set(&mut proc, SET_TARGET_PERSISTENCE, 24, a, 0)), proc.line("dset.persist_off"));
        assert_eq!(set(&mut proc, SET_SUPPORT_VIRTUAL_RESOLUTION, 24, a, 0), proc.line("dset.virtres_off"));
        assert_eq!(proc.call("DisplayConfigSetDeviceInfo", &[0]).0.to_string(), proc.line("dset.null"));
    }
}

#[test]
fn the_preferred_mode_is_the_runners_shape() {
    let (_root, procs) = procs("preferred");
    for mut proc in procs {
        let packet = proc.at(0x4000);
        assert_eq!(get(&mut proc, packet, GET_TARGET_PREFERRED_MODE, 80, gpu::DISPLAY_LUID, TARGET_ID, true), 0);
        let v: Vec<u32> = (0..15).map(|k| u32_at(&mut proc, packet + 20 + 4 * k)).collect();
        let got = format!(
            "0 w={} h={} pixelrate={} hsync={}/{} vsync={}/{} active={}x{} total={}x{} std={:#x} scan={}",
            v[0], v[1], u64::from(v[3]) | u64::from(v[4]) << 32, v[5], v[6], v[7], v[8], v[9], v[10], v[11], v[12], v[13], v[14]
        );
        assert_eq!(mask(&got, SCREEN_OWN), mask(&proc.line("di.preferred"), SCREEN_OWN));
        assert_eq!(field(&got, "active"), "1280x800");
    }
}

#[test]
fn set_display_config_keeps_what_is_in_use_as_the_runners() {
    let (_root, procs) = procs("set");
    for mut proc in procs {
        let (counts, paths, modes) = (proc.at(0x100), proc.at(0x1000), proc.at(0x2000));
        let _ = proc.m.write_u32_at(counts, 64);
        let _ = proc.m.write_u32_at(counts + 4, 128);
        assert_eq!(proc.call("QueryDisplayConfig", &[2, counts, paths, counts + 4, modes, 0]).0, 0);
        let (np, nm) = (u64::from(u32_at(&mut proc, counts)), u64::from(u32_at(&mut proc, counts + 4)));
        let sdc = |proc: &mut Proc, arrays: bool, with_modes: bool, flags: u64| {
            let args = if arrays { [np, paths, if with_modes { nm } else { 0 }, if with_modes { modes } else { 0 }, flags] } else { [0, 0, 0, 0, flags] };
            proc.call("SetDisplayConfig", &args).0.to_string()
        };
        for (key, arrays, with_modes, flags) in [
            ("sdc.validate_supplied", true, true, 0x60),
            ("sdc.validate_supplied_nomodes", true, false, 0x60),
            ("sdc.validate_internal", false, false, 0x41),
            ("sdc.validate_extend", false, false, 0x44),
            ("sdc.validate_clone", false, false, 0x42),
            ("sdc.validate_external", false, false, 0x48),
            ("sdc.validate_supplied_topo", false, false, 0x50),
            ("sdc.flags0", true, true, 0),
            ("sdc.validate_only", true, true, 0x40),
            ("sdc.validate_both", true, true, 0x61),
            ("sdc.supplied_nullpaths", false, false, 0x60),
            ("sdc.apply_same", true, true, 0x4A0),
        ] {
            assert_eq!(sdc(&mut proc, arrays, with_modes, flags), proc.line(key), "{key}, 64-bit {}", proc.x64);
        }
        // Another mode: the source mode's size changed.
        for i in 0..nm {
            let at = modes + i * MODE_INFO;
            if u32_at(&mut proc, at) == 1 {
                let _ = proc.m.write_u32_at(at + 16, 12345);
                let _ = proc.m.write_u32_at(at + 20, 777);
            }
        }
        assert_eq!(sdc(&mut proc, true, true, 0x60), proc.line("sdc.validate_badmode"));
        // The screen kept its mode.
        assert_eq!(active_path(&mut proc), (gpu::DISPLAY_LUID, 0, TARGET_ID));
        assert_eq!(displays(&proc.ctx)[0].mode, adapter::Mode::new(1280, 800));
    }
}

/// EnumDisplayDevices(device, index, &DISPLAY_DEVICE of `cb` in 2000
/// bytes of 0xCC, flags) as the probe prints it.
fn edd(proc: &mut Proc, wide: bool, device: Option<&str>, index: u32, cb: u32, flags: u32) -> (u64, u32, usize) {
    let out = proc.at(0x5000);
    fill(proc, out, 2000);
    let _ = proc.m.write_u32_at(out, cb);
    let device = device.map_or(0, |text| proc.text(0x5800, text, wide));
    let function = if wide { "EnumDisplayDevicesW" } else { "EnumDisplayDevicesA" };
    let (r, error) = proc.call(function, &[device, u64::from(index), out, u64::from(flags)]);
    (r, error, written_end(proc, out, 2000))
}

/// A DISPLAY_DEVICE's line as the probe's `edd_print` (W) prints it.
fn edd_line(proc: &mut Proc, (r, error, end): (u64, u32, usize)) -> String {
    if r == 0 {
        return format!("0 err={error} written_end={end}");
    }
    let out = proc.at(0x5000);
    let id = wide_at(proc, out + 328);
    format!(
        "1 err={error} cb={} name={} string={} flags={:#x} id_shape={} key={} written_end={end} id_is_monitor_path_icase={} id_is_monitor_path={}",
        u32_at(proc, out),
        wide_at(proc, out + 4),
        wide_at(proc, out + 68),
        u32_at(proc, out + 324),
        shape(&id),
        wide_at(proc, out + 584),
        id.eq_ignore_ascii_case(monitor::INTERFACE_PATH) as u8,
        (id == monitor::INTERFACE_PATH) as u8
    )
}

/// A monitor's line with its PnP ID's and instance's own characters
/// normalized.
fn monitor_line(line: &str) -> String {
    // (The last error is left out: OTW's 32-bit calls may clear it.)
    let line = &mask(line, &["err"]);
    match line.split(' ').find_map(|token| token.strip_prefix("id_shape=")) {
        Some(shape) => line.replace(shape, &normalized(shape)),
        None => line.to_string(),
    }
}

/// An adapter's line with its name left out.
fn adapter_line(line: &str) -> String {
    mask(&line.replace(gpu::DISPLAY_DESCRIPTION, "S").replace(RUNNER_ADAPTER, "S"), &["id_shape", "key", "err"])
}

#[test]
fn enum_display_devices_lists_the_adapter_and_its_monitor_as_the_runners() {
    let (_root, procs) = procs("edd");
    for mut proc in procs {
        // The adapters: one, the Basic Display Driver where the runners
        // have Hyper-V's.
        let adapter = edd(&mut proc, true, None, 0, 840, 0);
        let line = edd_line(&mut proc, adapter);
        assert_eq!(adapter_line(&line), adapter_line(&proc.line("edd.null.0")));
        let out = proc.at(0x5000);
        assert_eq!(wide_at(&mut proc, out + 68), gpu::DISPLAY_DESCRIPTION);
        let got = edd(&mut proc, true, None, 1, 840, 0);
        assert_eq!(monitor_line(&edd_line(&mut proc, got)), monitor_line(&proc.line("edd.null.1")));
        // The display's monitor, with each flag; no second one.
        for index in 0..3 {
            for flags in [0u32, 1, 2, 0x8000_0000] {
                let got = edd(&mut proc, true, Some(r"\\.\DISPLAY1"), index, 840, flags);
                let line = edd_line(&mut proc, got);
                let key = format!("edd.d1.{index}.flags{flags:x}");
                assert_eq!(monitor_line(&line), monitor_line(&proc.line(&key)), "{key}, 64-bit {}", proc.x64);
            }
        }
        // The names the monitor is found by.
        for (i, name) in [r"\\.\DISPLAY1", r"\\.\display1", "DISPLAY1", "", r"\\.\DISPLAY9", r"\\.\DISPLAY1\Monitor0", r"\\.\DISPLAY1 "].iter().enumerate() {
            let got = edd(&mut proc, true, Some(name), 0, 840, 0);
            let line = edd_line(&mut proc, got);
            let key = format!("edd.name{i}");
            assert_eq!(monitor_line(&line), monitor_line(&proc.line(&key)), "{key}");
        }
        // Any cb: written as far as it says.
        for cb in [0u32, 4, 100, 328, 584, 839, 940, 424] {
            for (tag, device, flags) in [("null", None, 0), ("mon", Some(r"\\.\DISPLAY1"), 1)] {
                let (r, error, _) = edd(&mut proc, true, device, 0, cb, flags);
                let out = proc.at(0x5000);
                let end = written_end(&mut proc, out + 4, 1996) + 4;
                let got = format!("{r} err={error} written_end={end} cb_after={}", u32_at(&mut proc, out));
                assert_eq!(monitor_line(&got), monitor_line(&proc.line(&format!("edd.cb{cb}.{tag}"))), "cb {cb} {tag}");
            }
        }
        // The ANSI forms.
        let (r, error, end) = edd(&mut proc, false, None, 0, 424, 0);
        let out = proc.at(0x5000);
        let ansi = |proc: &mut Proc, at: u64| String::from_utf8(crate::win32::read_cstr_at(proc.m.as_mut(), at)).unwrap();
        let line = format!("{r} err={error} name={} string={} flags={:#x} written_end={end}", ansi(&mut proc, out + 4), ansi(&mut proc, out + 36), u32_at(&mut proc, out + 164));
        assert_eq!(adapter_line(&line), adapter_line(&proc.line("edda.null.0")));
        for index in 0..2 {
            for flags in 0..2 {
                let (r, error, end) = edd(&mut proc, false, Some(r"\\.\DISPLAY1"), index, 424, flags);
                let key = format!("edda.d1.{index}.flags{flags}");
                let line = if r == 0 {
                    format!("0 err={error}")
                } else {
                    let id = ansi(&mut proc, out + 168);
                    format!(
                        "1 name={} string={} flags={:#x} id_shape={} key={} id_is_monitor_path_icase={} written_end={end}",
                        ansi(&mut proc, out + 4),
                        ansi(&mut proc, out + 36),
                        u32_at(&mut proc, out + 164),
                        shape(&id),
                        ansi(&mut proc, out + 296),
                        id.eq_ignore_ascii_case(monitor::INTERFACE_PATH) as u8
                    )
                };
                assert_eq!(monitor_line(&line), monitor_line(&proc.line(&key)), "{key}");
            }
        }
        let (r, error, _) = edd(&mut proc, false, None, 0, 840, 0);
        let end = written_end(&mut proc, out + 4, 1996) + 4;
        assert_eq!(monitor_line(&format!("{r} err={error} written_end={end}")), monitor_line(&proc.line("edda.cbW")));
    }
}

#[test]
fn the_monitor_s_device_id_is_setupapi_s_and_its_driver_key() {
    let (_root, procs) = procs("eddids");
    for mut proc in procs {
        let out = proc.at(0x5000);
        assert_eq!(edd(&mut proc, true, Some(r"\\.\DISPLAY1"), 0, 840, 0).0, 1);
        assert_eq!(wide_at(&mut proc, out + 4), r"\\.\DISPLAY1\Monitor0");
        assert_eq!(wide_at(&mut proc, out + 68), monitor::DESCRIPTION);
        assert_eq!(wide_at(&mut proc, out + 328), format!(r"MONITOR\OTW0001\{}", monitor::DRIVER));
        assert_eq!(wide_at(&mut proc, out + 584), format!(r"\Registry\Machine\System\CurrentControlSet\Control\Class\{}", monitor::DRIVER));
        assert_eq!(edd(&mut proc, true, Some(r"\\.\DISPLAY1"), 0, 840, 1).0, 1);
        assert_eq!(wide_at(&mut proc, out + 328), monitor::LISTED_INTERFACE_PATH);
        // The ID with the interface name is SETUPAPI's monitor interface.
        let class = proc.guid(0x100, MONITOR_IF);
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[class, 0, 0, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT]);
        let size = proc.data_size();
        let interface = proc.data(0x300, size);
        assert_eq!(proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, 0, interface]), (1, 0));
        let detail = proc.at(0x1000);
        let _ = proc.m.write_u32_at(detail, if proc.x64 { 8 } else { 6 });
        assert_eq!(proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, detail, 1024, 0, 0]), (1, 0));
        assert!(wide_at(&mut proc, detail + 4).eq_ignore_ascii_case(monitor::LISTED_INTERFACE_PATH));
    }
}

/// Qt 6's QWindowsScreenData: the screen's GDI name (GetMonitorInfoW),
/// QueryDisplayConfig's paths, the one whose source is that name, its
/// target's name, then SETUPAPI's interface of that path and the EDID in
/// its device's hardware key.
#[test]
fn qt_names_each_screen_s_monitor_and_reads_its_edid() {
    let (_root, procs) = procs("qt");
    for mut proc in procs {
        let monitor_handle = proc.call("MonitorFromWindow", &[0, 1]).0;
        assert_ne!(monitor_handle, 0);
        let info = proc.at(0x200);
        let _ = proc.m.write_u32_at(info, 104); // MONITORINFOEXW
        assert_eq!(proc.call("GetMonitorInfoW", &[monitor_handle, info]).0, 1);
        let device = wide_at(&mut proc, info + 40);
        assert_eq!(device, r"\\.\DISPLAY1");

        let (counts, paths, modes) = (proc.at(0x100), proc.at(0x1000), proc.at(0x2000));
        assert_eq!(proc.call("GetDisplayConfigBufferSizes", &[2, counts, counts + 4]).0, 0);
        assert_eq!((u32_at(&mut proc, counts), u32_at(&mut proc, counts + 4)), (1, 2));
        assert_eq!(proc.call("QueryDisplayConfig", &[2, counts, paths, counts + 4, modes, 0]).0, 0);
        let packet = proc.at(0x4000);
        let mut found = None;
        for i in 0..u64::from(u32_at(&mut proc, counts)) {
            let path = paths + i * PATH_INFO;
            let adapter = proc.m.read_u64_at(path).unwrap();
            let source = u32_at(&mut proc, path + 8);
            assert_eq!(get(&mut proc, packet, GET_SOURCE_NAME, 84, adapter, source, true), 0);
            if wide_at(&mut proc, packet + 20) != device {
                continue;
            }
            let target_adapter = proc.m.read_u64_at(path + 20).unwrap();
            let target = u32_at(&mut proc, path + 28);
            assert_eq!(get(&mut proc, packet, GET_TARGET_NAME, 420, target_adapter, target, true), 0);
            let flags = u32_at(&mut proc, packet + 20);
            let ids = (proc.m.read_bytes_at(packet + 28, 2).unwrap(), proc.m.read_bytes_at(packet + 30, 2).unwrap());
            found = Some((flags, ids, wide_at(&mut proc, packet + 36), wide_at(&mut proc, packet + 164)));
        }
        let (flags, (manufacturer, product), name, path) = found.expect("a path for the screen");
        assert_eq!(flags & 0x5, 0x5, "the name from the EDID, its IDs valid");
        assert_eq!(name, "OTW Display");

        // SETUPAPI: the monitor interfaces' set, the interface of that
        // path (DIODI_NO_ADD), its device, the device's EDID.
        let class = proc.guid(0x180, MONITOR_IF);
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[class, 0, 0, DIGCF_DEVICEINTERFACE]);
        let at = proc.text(0x6000, &path, true);
        let size = proc.data_size();
        let interface = proc.data(0x300, size);
        assert_eq!(proc.call("SetupDiOpenDeviceInterfaceW", &[set, at, DIODI_NO_ADD, interface]).0, 1);
        let dev = proc.data(0x400, size);
        let detail = proc.at(0x3000);
        let _ = proc.m.write_u32_at(detail, if proc.x64 { 8 } else { 6 });
        assert_eq!(proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, detail, 1024, 0, dev]), (1, 0));
        let key = proc.call("SetupDiOpenDevRegKey", &[set, dev, 1, 0, 1, KEY_READ]).0;
        assert_ne!(key, proc.invalid());
        let value = proc.text(0x6800, "EDID", true);
        let (kind, len, buffer) = (proc.at(0x6900), proc.at(0x6908), proc.at(0x7000));
        let _ = proc.m.write_u32_at(len, 256);
        assert_eq!(proc.call("RegQueryValueExW", &[key, value, 0, kind, buffer, len]).0, 0);
        let got = u32_at(&mut proc, len) as usize;
        let edid = proc.m.read_bytes_at(buffer, got).unwrap();
        assert_eq!(edid, monitor::current_edid(&proc.ctx).to_vec());
        // The EDID and the target's name agree: Qt's manufacturer, model
        // and serial number come from it.
        assert_eq!(manufacturer, edid[8..10].to_vec());
        assert_eq!(product, edid[10..12].to_vec());
        let descriptor = edid[54..126].chunks(18).find(|d| d[..3] == [0, 0, 0] && d[3] == 0xFC).expect("a name descriptor");
        assert_eq!(String::from_utf8_lossy(&descriptor[5..]).split('\n').next().unwrap(), name);
        assert_eq!(proc.call("RegCloseKey", &[key]).0, 0);
    }
}

/// Chromium's DisplayConfig colour lookup: for each active path the
/// target's advanced colour and SDR white level, by the path's adapter
/// (DXGI's display adapter's LUID).
#[test]
fn chromium_finds_an_sdr_monitor_on_each_path() {
    let (_root, procs) = procs("chromium");
    for mut proc in procs {
        let (a, _, tid) = active_path(&mut proc);
        assert_eq!(a, gpu::DISPLAY_LUID);
        let packet = proc.at(0x4000);
        let _ = proc.m.write_bytes_at(packet, &[0; 32]);
        assert_eq!(get(&mut proc, packet, GET_ADVANCED_COLOR_INFO, 32, a, tid, false), 0);
        // Not supported, not enabled, not enforced, not force-disabled;
        // RGB, 8 bits a channel.
        assert_eq!((u32_at(&mut proc, packet + 20), u32_at(&mut proc, packet + 24), u32_at(&mut proc, packet + 28)), (0, 0, 8));
        assert_eq!(get(&mut proc, packet, GET_SDR_WHITE_LEVEL, 24, a, tid, false), 0);
        assert_eq!(u32_at(&mut proc, packet + 20) * 80 / 1000, 80, "80 nits");
        // Turning advanced colour on is not supported.
        let _ = proc.m.write_u32_at(packet, SET_ADVANCED_COLOR_STATE);
        let _ = proc.m.write_u32_at(packet + 4, 24);
        let _ = proc.m.write_u32_at(packet + 20, 1);
        assert_eq!(proc.call("DisplayConfigSetDeviceInfo", &[packet]).0, 50);
    }
}

#[test]
fn the_adapter_s_interface_is_setupapi_s() {
    let (_root, procs) = procs("adapter");
    for mut proc in procs {
        let class = proc.guid(0x100, DISPLAY_IF);
        let (set, _) = proc.call("SetupDiGetClassDevsW", &[class, 0, 0, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT]);
        let size = proc.data_size();
        let interface = proc.data(0x300, size);
        assert_eq!(proc.call("SetupDiEnumDeviceInterfaces", &[set, 0, class, 0, interface]), (1, 0));
        let detail = proc.at(0x1000);
        let _ = proc.m.write_u32_at(detail, if proc.x64 { 8 } else { 6 });
        assert_eq!(proc.call("SetupDiGetDeviceInterfaceDetailW", &[set, interface, detail, 1024, 0, 0]), (1, 0));
        let path = wide_at(&mut proc, detail + 4);
        let packet = proc.at(0x4000);
        assert_eq!(get(&mut proc, packet, GET_ADAPTER_NAME, 276, gpu::DISPLAY_LUID, 0, true), 0);
        let named = wide_at(&mut proc, packet + 20);
        assert!(named.eq_ignore_ascii_case(&path), "{named} {path}");
        assert_eq!(ends(&named, '#'), r"\\?\ROOT...#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}");
    }
}
