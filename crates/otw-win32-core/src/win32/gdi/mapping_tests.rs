//! The metric mapping modes against Windows (#1454): ext1454.c's lines
//! (`testdata/ext1454-windows.txt`, a 64-bit program; the 32-bit one's
//! LPtoDP lines in `ext1454-x86-windows.txt`, the rest the same), each
//! replayed on a DC of OTW's at the runner's 1024 x 768.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::mapping::metric_extents;
use super::test_support::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/ext1454-windows.txt");
const WINDOWS_X86: &str = include_str!("testdata/ext1454-x86-windows.txt");

const MODES: [(&str, u32); 8] = [
    ("TEXT", 1),
    ("LOMETRIC", 2),
    ("HIMETRIC", 3),
    ("LOENGLISH", 4),
    ("HIENGLISH", 5),
    ("TWIPS", 6),
    ("ISOTROPIC", 7),
    ("ANISOTROPIC", 8),
];

fn mode_of(name: &str) -> u32 {
    MODES.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("mode {name}")).1
}

/// A memory DC of a 64-bit (`x64`) or 32-bit program on the runner's
/// 1024 x 768 screen.
fn dc(x64: bool) -> (ApiContext, Reads, u32) {
    let (ctx, mut memory) = setup();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().x64 = x64;
    let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    (ctx, memory, hdc)
}

fn read_i32(memory: &mut Reads, at: u32) -> i32 {
    i32::from_le_bytes(memory.read_bytes(at, 4).expect("memory").try_into().expect("4 bytes"))
}

fn pair(ctx: &ApiContext, memory: &mut Reads, name: &str, hdc: u32) -> (i32, i32) {
    gdi(ctx, memory, name, &[hdc, 0x400]);
    (read_i32(memory, 0x400), read_i32(memory, 0x404))
}

/// `ext DC LABEL: window CX CY viewport CX CY org X Y vorg X Y mode M` as
/// OTW prints it.
fn ext_line(ctx: &ApiContext, memory: &mut Reads, hdc: u32, label: &str) -> String {
    let (w, v) = (pair(ctx, memory, "GetWindowExtEx", hdc), pair(ctx, memory, "GetViewportExtEx", hdc));
    let (o, vo) = (pair(ctx, memory, "GetWindowOrgEx", hdc), pair(ctx, memory, "GetViewportOrgEx", hdc));
    let mode = gdi(ctx, memory, "GetMapMode", &[hdc]);
    let name = MODES.iter().find(|(_, m)| *m == mode).map_or("?", |(n, _)| n);
    format!("ext screen {label}: window {} {} viewport {} {} org {} {} vorg {} {} mode {name}", w.0, w.1, v.0, v.1, o.0, o.1, vo.0, vo.1)
}

/// LPtoDP or DPtoLP of (v, v).
fn convert(ctx: &ApiContext, memory: &mut Reads, hdc: u32, name: &str, v: i32) -> (i32, i32) {
    memory.write_bytes(0x500, &[v.to_le_bytes(), v.to_le_bytes()].concat());
    assert_eq!(gdi(ctx, memory, name, &[hdc, 0x500, 1]), 1);
    (read_i32(memory, 0x500), read_i32(memory, 0x504))
}

/// Each `lp2dp`, `dp2lp` and `sweep` line of the screen DC in `windows`
/// that OTW answers otherwise, as `line: V windows X,Y ours X,Y`.
fn points_off(windows: &str, x64: bool) -> Vec<String> {
    let mut off = Vec::new();
    for line in windows.lines() {
        let Some((head, items)) = line.split_once(':') else {
            continue;
        };
        let words: Vec<&str> = head.split_whitespace().collect();
        if words.get(1) != Some(&"screen") {
            continue;
        }
        let (name, mode, values): (&str, &str, Vec<(i32, (i32, i32))>) = match words[0] {
            "lp2dp" | "dp2lp" => (
                words[0],
                words[2],
                items
                    .split_whitespace()
                    .map(|item| {
                        let (v, xy) = item.split_once('>').expect(">");
                        let (x, y) = xy.split_once(',').expect(",");
                        (v.parse().expect("v"), (x.parse().expect("x"), y.parse().expect("y")))
                    })
                    .collect(),
            ),
            "sweep" => {
                let from: i32 = words[4].split("..").next().expect("from").parse().expect("from");
                (
                    words[3],
                    words[2],
                    items
                        .split_whitespace()
                        .enumerate()
                        .map(|(i, xy)| {
                            let (x, y) = xy.split_once('/').expect("/");
                            (from + i as i32, (x.parse().expect("x"), y.parse().expect("y")))
                        })
                        .collect(),
                )
            }
            _ => continue,
        };
        let (ctx, mut memory, hdc) = dc(x64);
        // (MM_ISOTROPIC's lines: entered from MM_LOMETRIC.)
        gdi(&ctx, &mut memory, "SetMapMode", &[hdc, mode_of(mode)]);
        let call = if name == "lp2dp" { "LPtoDP" } else { "DPtoLP" };
        for (v, windows) in values {
            let ours = convert(&ctx, &mut memory, hdc, call, v);
            if ours != windows {
                off.push(format!("{} {mode} {name}: {v} windows {windows:?} ours {ours:?}", words[0]));
            }
        }
    }
    off
}

#[test]
fn the_metric_modes_extents_are_the_screens_size_in_their_units() {
    let (ctx, mut memory, hdc) = dc(true);
    let lines: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("ext screen ")).collect();
    for mode in ["TEXT", "LOMETRIC", "HIMETRIC", "LOENGLISH", "HIENGLISH", "TWIPS"] {
        gdi(&ctx, &mut memory, "SetMapMode", &[hdc, mode_of(mode)]);
        let ours = ext_line(&ctx, &mut memory, hdc, mode);
        assert!(lines.contains(&ours.as_str()), "{ours}");
    }
    assert_eq!(metric_extents(2, (1024, 768)), Some(((2709, 2032), (1024, -768))));
    // At 1920 x 1080 (508000 x 285750 micrometres): 2857.5 is 2858.
    assert_eq!(metric_extents(2, (1920, 1080)), Some(((5080, 2858), (1920, -1080))));
    assert_eq!(metric_extents(4, (1920, 1080)), Some(((2000, 1125), (1920, -1080))));
    assert_eq!(metric_extents(6, (1920, 1080)), Some(((28800, 16200), (1920, -1080))));
    assert_eq!(metric_extents(7, (1920, 1080)), None);
}

/// SetMapMode back and forth, as `ext screen` lines from
/// `TEXT-after-LOMETRIC` on: MM_ISOTROPIC from any mode is MM_LOMETRIC's
/// extents, MM_ANISOTROPIC keeps what it finds, the mode the DC is in
/// changes nothing, a metric mode's extents cannot be set, the origins
/// stay.
#[test]
fn set_map_mode_back_and_forth_is_windows() {
    let (ctx, mut memory, hdc) = dc(true);
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("ext screen ")).skip(6).collect();
    let set = |memory: &mut Reads, name: &str, x: i32, y: i32| gdi(&ctx, memory, name, &[hdc, x as u32, y as u32, 0]);
    let mut ours = Vec::new();
    let mut step = |memory: &mut Reads, modes: &[&str], label: &str| {
        for mode in modes {
            gdi(&ctx, memory, "SetMapMode", &[hdc, mode_of(mode)]);
        }
        ours.push(ext_line(&ctx, memory, hdc, label));
    };
    step(&mut memory, &["LOMETRIC", "TEXT"], "TEXT-after-LOMETRIC");
    step(&mut memory, &["LOMETRIC", "ISOTROPIC"], "ISOTROPIC-after-LOMETRIC");
    step(&mut memory, &["TWIPS", "ISOTROPIC"], "ISOTROPIC-after-TWIPS");
    step(&mut memory, &["TEXT", "ISOTROPIC"], "ISOTROPIC-after-TEXT");
    step(&mut memory, &["HIENGLISH", "ANISOTROPIC"], "ANISOTROPIC-after-HIENGLISH");
    step(&mut memory, &["TEXT", "ANISOTROPIC"], "ANISOTROPIC-after-TEXT");
    gdi(&ctx, &mut memory, "SetMapMode", &[hdc, 7]);
    set(&mut memory, "SetWindowExtEx", 100, 100);
    set(&mut memory, "SetViewportExtEx", 50, 30);
    step(&mut memory, &[], "ISOTROPIC-100-to-50x30");
    step(&mut memory, &["ISOTROPIC"], "ISOTROPIC-again");
    step(&mut memory, &["LOMETRIC"], "LOMETRIC-after-ISOTROPIC");
    assert_eq!((set(&mut memory, "SetWindowExtEx", 10, 10), set(&mut memory, "SetViewportExtEx", 10, 10)), (1, 1));
    step(&mut memory, &[], "LOMETRIC-after-set");
    set(&mut memory, "SetViewportOrgEx", 7, 9);
    set(&mut memory, "SetWindowOrgEx", 3, 5);
    step(&mut memory, &["TWIPS"], "TWIPS-after-orgs");
    step(&mut memory, &["TEXT"], "TEXT-after-orgs");
    set(&mut memory, "SetViewportOrgEx", 0, 0);
    set(&mut memory, "SetWindowOrgEx", 0, 0);
    for mode in ["LOMETRIC", "HIMETRIC", "LOENGLISH", "HIENGLISH", "TWIPS"] {
        step(&mut memory, &[mode, "ISOTROPIC"], &format!("ISOTROPIC-after-{mode}"));
    }
    assert_eq!(ours, windows);
}

/// MM_LOMETRIC and MM_LOENGLISH scale across and down a little apart at
/// the screen's extents, but make a square font in GM_ADVANCED, as
/// Windows' (hfont1254.c rounds 1281 and 1354): only a real stretch is
/// one.
#[test]
fn the_metric_modes_make_a_square_font_in_gm_advanced() {
    let (ctx, mut memory, hdc) = dc(true);
    gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 2]);
    let stretched = |memory: &mut Reads, mode: u32| {
        gdi(&ctx, memory, "SetMapMode", &[hdc, mode]);
        crate::win32::ttfont::device_stretched(&ctx.shared.borrow().gdi.dcs[&hdc].attrs)
    };
    assert!(!stretched(&mut memory, 2));
    assert!(!stretched(&mut memory, 4));
    assert!(super::mapping::square(1024.0 / 2709.0, 768.0 / 2032.0));
    assert!(super::mapping::square(1024.0 / 1067.0, 0.96));
    assert!(!super::mapping::square(1.5, 1.0));
    gdi(&ctx, &mut memory, "SetMapMode", &[hdc, 8]);
    gdi(&ctx, &mut memory, "SetWindowExtEx", &[hdc, 2, 3, 0]);
    assert!(stretched(&mut memory, 8));
}

#[test]
fn get_device_caps_is_the_runners_screen() {
    let (ctx, mut memory, hdc) = dc(true);
    // HORZSIZE VERTSIZE HORZRES VERTRES LOGPIXELSX LOGPIXELSY
    // DESKTOPHORZRES DESKTOPVERTRES ASPECTX ASPECTY ASPECTXY
    let caps: Vec<String> = [4, 6, 8, 10, 88, 90, 118, 117, 40, 42, 44].iter().map(|&i| (gdi(&ctx, &mut memory, "GetDeviceCaps", &[hdc, i]) as i32).to_string()).collect();
    assert_eq!(format!("caps screen {}", caps.join(" ")), WINDOWS.lines().next().expect("caps"));
}

/// Every LPtoDP and DPtoLP of the screen DC's lines is Windows' for a
/// 64-bit program: the ladder from -100000 to 1000000 and every point
/// from -40 to 400 in each metric mode (before #1454, with 254 tenths to
/// 96 pixels and exact arithmetic, MM_HIMETRIC's 13 was pixel 0, not 1,
/// and DPtoLP cut the logical point down: MM_LOMETRIC's device 1 was 2,
/// not 3).
#[test]
fn lp_to_dp_and_dp_to_lp_are_windows_for_a_64_bit_program() {
    assert_eq!(points_off(WINDOWS, true), Vec::<String>::new());
}

/// A 32-bit program's LPtoDP cuts the sixteenths down: MM_LOENGLISH's 13
/// is 12.476 pixels, 199 sixteenths and pixel 12 (a 64-bit program's 200
/// and 13).
#[test]
fn lp_to_dp_is_windows_for_a_32_bit_program() {
    assert_eq!(points_off(WINDOWS_X86, false), Vec::<String>::new());
    let (ctx, mut memory, hdc) = dc(false);
    gdi(&ctx, &mut memory, "SetMapMode", &[hdc, 4]);
    assert_eq!(convert(&ctx, &mut memory, hdc, "LPtoDP", 13), (12, -12));
    let (ctx, mut memory, hdc) = dc(true);
    gdi(&ctx, &mut memory, "SetMapMode", &[hdc, 4]);
    assert_eq!(convert(&ctx, &mut memory, hdc, "LPtoDP", 13), (13, -12));
}
