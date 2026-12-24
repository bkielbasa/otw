//! Touch and gestures without a digitizer as `raw1612.c` measured them on
//! Windows Server 2025 (runs 51596183513, 51596692433), in a 64-bit and a
//! 32-bit process (`testdata/raw1612-*-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::rawinput::tests::{Process, WIN};
use crate::win32::GuestMemory;

const X64: &str = include_str!("../testdata/raw1612-x64-windows.txt");
const X86: &str = include_str!("../testdata/raw1612-x86-windows.txt");
const CFG: u32 = 0x6000;
const COUNT: u32 = 0x5F00;
const CHILD: u32 = 0x0001_0050;

fn field(line: &str, name: &str) -> i64 {
    let at = line.find(&format!(" {name}=")).unwrap_or_else(|| panic!("{name} in {line}")) + name.len() + 2;
    let text: String = line[at..].chars().take_while(|c| !c.is_whitespace()).collect();
    match text.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex, 16).unwrap(),
        None => text.parse().unwrap(),
    }
}

fn line<'a>(text: &'a str, start: &str) -> &'a str {
    text.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no line {start:?}"))
}

fn want(text: &str, label: &str) -> (i64, i64) {
    let l = line(text, label);
    (field(l, "ok"), field(l, "err"))
}

fn answer(p: &mut Process, name: &str, args: &[u32]) -> (i64, i64) {
    p.clear_error();
    let ok = p.call(name, args);
    (i64::from(ok), i64::from(p.error()))
}

/// GESTURECONFIGs (id, want, block) at CFG.
fn configs(p: &mut Process, list: &[(u32, u32, u32)]) {
    for (i, &(id, want, block)) in list.iter().enumerate() {
        let va = CFG + i as u32 * 12;
        let _ = p.m.write_u32(va, id);
        let _ = p.m.write_u32(va + 4, want);
        let _ = p.m.write_u32(va + 8, block);
    }
}

/// GetGestureConfig of GID_ZOOM ... GID_PRESSANDTAP as `gesture_ids`
/// printed it: (ok, n, err) and each (id, want, block).
fn gesture_ids(p: &mut Process, flags: u32) -> ((i64, i64, i64), Vec<(i64, i64, i64)>) {
    configs(p, &(3..8).map(|id| (id, 0xCC, 0xCC)).collect::<Vec<_>>());
    let _ = p.m.write_u32(COUNT, 5);
    p.clear_error();
    let ok = p.call("GetGestureConfig", &[WIN, 0, flags, COUNT, CFG, 12]);
    let head = (i64::from(ok), i64::from(p.m.read_u32(COUNT).unwrap()), i64::from(p.error()));
    let rows = (0..5).map(|i| (0..3).map(|f| i64::from(p.m.read_u32(CFG + i * 12 + f * 4).unwrap())).collect::<Vec<_>>()).map(|v| (v[0], v[1], v[2])).collect();
    (head, rows)
}

fn measured_ids(text: &str, tag: &str) -> ((i64, i64, i64), Vec<(i64, i64, i64)>) {
    let start = text.find(&format!("GetGestureConfig {tag} ok=")).unwrap_or_else(|| panic!("{tag}"));
    let mut lines = text[start..].lines();
    let head = lines.next().unwrap();
    let rows = lines.take_while(|l| l.starts_with("  id=")).map(|l| (field(l, "id"), field(l, "want"), field(l, "block"))).collect();
    ((field(head, "ok"), field(head, "n"), field(head, "err")), rows)
}

#[test]
fn no_touch_input_or_gesture_handle_exists() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        let (touch, info) = if x64 { (48, 56) } else { (40, 48) };
        assert_eq!(answer(&mut p, "GetTouchInputInfo", &[0x1234, 1, CFG, touch]), want(text, "GetTouchInputInfo bad"));
        assert_eq!(answer(&mut p, "GetTouchInputInfo", &[0, 1, CFG, touch]), want(text, "GetTouchInputInfo null"));
        assert_eq!(answer(&mut p, "GetTouchInputInfo", &[0x1234, 1, CFG, touch - 1]), want(text, "GetTouchInputInfo badsize"));
        assert_eq!(answer(&mut p, "CloseTouchInputHandle", &[0x1234]), want(text, "CloseTouchInputHandle bad"));
        assert_eq!(answer(&mut p, "CloseTouchInputHandle", &[0]), want(text, "CloseTouchInputHandle null"));
        let _ = p.m.write_u32(CFG, info);
        assert_eq!(answer(&mut p, "GetGestureInfo", &[0x1234, CFG]), want(text, "GetGestureInfo bad"));
        assert_eq!(answer(&mut p, "GetGestureInfo", &[0, CFG]), want(text, "GetGestureInfo null"));
        let _ = p.m.write_u32(CFG, 0);
        assert_eq!(answer(&mut p, "GetGestureInfo", &[0x1234, CFG]), want(text, "GetGestureInfo cbsize0"));
        assert_eq!(answer(&mut p, "GetGestureExtraArgs", &[0x1234, 4, CFG]), want(text, "GetGestureExtraArgs bad"));
        assert_eq!(answer(&mut p, "CloseGestureInfoHandle", &[0x1234]), want(text, "CloseGestureInfoHandle bad"));
        assert_eq!(answer(&mut p, "CloseGestureInfoHandle", &[0]), want(text, "CloseGestureInfoHandle null"));
        // No digitizer: SM_DIGITIZER, SM_MAXIMUMTOUCHES and SM_TABLETPC 0.
        let l = line(text, "SM_DIGITIZER=");
        for (index, name) in [(94, "SM_DIGITIZER"), (95, "SM_MAXIMUMTOUCHES"), (86, "SM_TABLETPC")] {
            assert_eq!(i64::from(p.call("GetSystemMetrics", &[index])), field(&format!(" {l}"), name), "{name}");
        }
    }
}

#[test]
fn touch_windows_are_registered_as_windows_registers_them() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        assert_eq!(answer(&mut p, "IsTouchWindow", &[WIN, 0]), (field(line(text, "IsTouchWindow null"), "ok"), 0));
        assert_eq!(answer(&mut p, "RegisterTouchWindow", &[WIN, 0]), want(text, "RegisterTouchWindow ok="));
        assert_eq!(answer(&mut p, "RegisterTouchWindow", &[WIN, 3]).0, field(line(text, "RegisterTouchWindow fine"), "ok"));
        let _ = p.m.write_u32(COUNT, 0xCC);
        assert_eq!(p.call("IsTouchWindow", &[WIN, COUNT]), 1);
        assert_eq!(i64::from(p.m.read_u32(COUNT).unwrap()), field(line(text, "RegisterTouchWindow fine"), "flags"));
        assert_eq!(answer(&mut p, "RegisterTouchWindow", &[WIN, 0x100]), want(text, "RegisterTouchWindow badflag"));
        assert_eq!(answer(&mut p, "RegisterTouchWindow", &[0, 0]), want(text, "RegisterTouchWindow null"));
        let desktop = p.call("GetDesktopWindow", &[]);
        assert_eq!(answer(&mut p, "RegisterTouchWindow", &[desktop, 0]), want(text, "RegisterTouchWindow desktop"));
        assert_eq!(answer(&mut p, "UnregisterTouchWindow", &[WIN]), want(text, "UnregisterTouchWindow ok="));
        assert_eq!(answer(&mut p, "UnregisterTouchWindow", &[WIN]), want(text, "UnregisterTouchWindow again"));
        assert_eq!(answer(&mut p, "UnregisterTouchWindow", &[0]), want(text, "UnregisterTouchWindow null"));
    }
}

#[test]
fn gesture_configuration_is_kept_as_windows_keeps_it() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        p.window(CHILD, 0x5000_0000, WIN);
        assert_eq!(gesture_ids(&mut p, 0), measured_ids(text, "valid-default"), "x64={x64}");
        assert_eq!(gesture_ids(&mut p, 1), measured_ids(text, "valid-default-ancestors"));
        // A parent's block: the child's with GCF_INCLUDE_ANCESTORS only.
        configs(&mut p, &[(3, 0, 1)]);
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 0, 1, CFG, 12]), want(text, "SetGestureConfig parent-block-zoom"));
        for (flags, tag) in [(0, "GetGestureConfig child ok="), (1, "GetGestureConfig child-ancestors")] {
            configs(&mut p, &[(3, 0xCC, 0xCC)]);
            let _ = p.m.write_u32(COUNT, 1);
            assert_eq!(p.call("GetGestureConfig", &[CHILD, 0, flags, COUNT, CFG, 12]), 1);
            assert_eq!(i64::from(p.m.read_u32(CFG + 8).unwrap()), field(line(text, tag), "block"), "{tag}");
        }
        configs(&mut p, &[(5, 1, 0), (7, 0, 1)]);
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 0, 2, CFG, 12]), want(text, "SetGestureConfig rotate-pat"));
        assert_eq!(gesture_ids(&mut p, 0), measured_ids(text, "valid-after-rotate-pat"));
        configs(&mut p, &[(6, 2, 0)]);
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 0, 1, CFG, 12]), want(text, "SetGestureConfig tft-badbit"));
        assert_eq!(gesture_ids(&mut p, 0), measured_ids(text, "valid-after-tft-badbit"));
        configs(&mut p, &[(1, 1, 0)]);
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 0, 1, CFG, 12]), want(text, "SetGestureConfig begin"));
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 1, 1, CFG, 12]), want(text, "SetGestureConfig reserved1"));
        let _ = p.m.write_u32(COUNT, 1);
        assert_eq!(answer(&mut p, "GetGestureConfig", &[WIN, 0, 4, COUNT, CFG, 12]), want(text, "GetGestureConfig badflag"));
        // Ids 0 ... 7 (GID_BEGIN, GID_END are none to ask): refused.
        configs(&mut p, &(0..8).map(|id| (id, 0, 0)).collect::<Vec<_>>());
        let _ = p.m.write_u32(COUNT, 8);
        assert_eq!(answer(&mut p, "GetGestureConfig", &[WIN, 0, 0, COUNT, CFG, 12]), want(text, "GetGestureConfig default"));
        configs(&mut p, &[(3, 0, 0)]);
        let _ = p.m.write_u32(COUNT, 1);
        assert_eq!(answer(&mut p, "GetGestureConfig", &[WIN, 0, 0, COUNT, CFG, 11]), want(text, "GetGestureConfig badsize"));
        let _ = p.m.write_u32(COUNT, 0);
        assert_eq!(answer(&mut p, "GetGestureConfig", &[WIN, 0, 0, COUNT, CFG, 12]), want(text, "GetGestureConfig n0"));
        let _ = p.m.write_u32(COUNT, 1);
        assert_eq!(answer(&mut p, "GetGestureConfig", &[0, 0, 0, COUNT, CFG, 12]), want(text, "GetGestureConfig nullwin"));
        configs(&mut p, &[(4, 2, 8)]);
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 0, 1, CFG, 12]), want(text, "SetGestureConfig pan"));
        assert_eq!(gesture_ids(&mut p, 0), measured_ids(text, "valid-after-pan"));
        configs(&mut p, &[(0, 1, 0)]);
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 0, 1, CFG, 12]), want(text, "SetGestureConfig all"));
        assert_eq!(gesture_ids(&mut p, 0), measured_ids(text, "valid-after-all"));
        configs(&mut p, &[(99, 1, 0)]);
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 0, 1, CFG, 12]), want(text, "SetGestureConfig badid"));
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 0, 1, CFG, 16]), want(text, "SetGestureConfig badsize"));
        assert_eq!(answer(&mut p, "SetGestureConfig", &[WIN, 0, 0, CFG, 12]), want(text, "SetGestureConfig n0"));
        assert_eq!(answer(&mut p, "SetGestureConfig", &[0, 0, 1, CFG, 12]), want(text, "SetGestureConfig nullwin"));
    }
}
