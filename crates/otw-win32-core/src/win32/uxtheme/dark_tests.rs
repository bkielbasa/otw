//! Which of a class's themes a program in the dark app mode is given
//! (#2713), against Windows' answers: testdata/theme2713-windows.txt, the
//! probe `theme2713.c`, and the colours LibreOffice takes from them:
//! testdata/label2713-windows.txt, `label2713.c`. The menus are
//! `menu_tests`' (#2654). OTW's parts are in its own colours; what is
//! replayed is the light or the dark ones.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::theme::{self, Mode};

const KEPT: &str = include_str!("../testdata/theme2713-windows.txt");

/// The probe's windows.
const WINDOWS: [(&str, u32); 6] = [("no-window", 0), ("plain", 0x100), ("allowed", 0x104), ("set-Explorer", 0x108), ("set-Explorer-allowed", 0x10C), ("set-DarkMode_Explorer", 0x110)];

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "UxTheme.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// A program that called SetPreferredAppMode(`mode`), with those windows.
fn program(mode: u32, x64: bool) -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        let state = &mut shared.uxtheme;
        state.app_mode = mode;
        for (name, hwnd) in WINDOWS {
            if name.ends_with("allowed") || name == "set-DarkMode_Explorer" {
                state.dark_windows.insert(hwnd);
            }
            if let Some(app) = name.strip_prefix("set-") {
                state.window_names.insert(hwnd, (Some(app.trim_end_matches("-allowed").into()), None));
            }
        }
    }
    ctx
}

fn replay(x64: bool) {
    let mut memory = Sparse::new(if x64 { 8 } else { 4 });
    let mut ctx = program(0, x64);
    let mut seen = (0, 0);
    // (0xRRGGBB, or a COLORREF: bright is bright.)
    let light = |colour: u32| (colour >> 8 & 0xFF) > 0x80;
    for line in KEPT.lines().filter(|l| !l.starts_with('#')) {
        if let Some(round) = line.strip_prefix("== apps light ") {
            let (apps_light, mode) = round.split_once(": ").unwrap().0.split_once(" mode ").unwrap();
            theme::set_mode(if apps_light == "1" { Mode::Light } else { Mode::Dark });
            ctx = program(mode.parse().unwrap_or(0), x64);
            continue;
        }
        let (asked, colours) = line.rsplit_once(": ").unwrap();
        let (list, how) = asked.rsplit_once(' ').unwrap();
        let hwnd = WINDOWS.iter().find(|(name, _)| *name == how).unwrap().1;
        for (i, unit) in list.encode_utf16().chain([0]).enumerate() {
            memory.write_bytes(0x200 + 2 * i as u32, &unit.to_le_bytes()).unwrap();
        }
        let handle = call(&ctx, &mut memory, "OpenThemeData", &[hwnd, 0x200]);
        assert_ne!(handle, 0, "{line}");
        let colours: Vec<Option<u32>> = colours.split(' ').map(|c| u32::from_str_radix(c, 16).ok()).collect();
        let (fill, text) = (colours[0], colours[3].unwrap());
        // Windows' theme is a dark one when its text is white.
        let dark = light(text);
        assert_eq!(theme_of(handle).unwrap().name().starts_with("DarkMode"), dark, "{line} (x64 {x64})");
        // The text and the ground it is written on, as LibreOffice asks.
        if let Some(fill) = fill.filter(|_| colours[1].is_some()) {
            for (part, state) in [(0, 0), (1, 1)] {
                let mut colour = |property: u32| {
                    assert_eq!(call(&ctx, &mut memory, "GetThemeColor", &[handle, part, state, property, 0x400]), 0, "{line}");
                    memory.read_u32(0x400).unwrap()
                };
                assert_eq!((light(colour(3802)), light(colour(3803))), (light(fill), dark), "{line} part {part} (x64 {x64})");
            }
        }
        if dark { seen.0 += 1 } else { seen.1 += 1 }
    }
    theme::set_mode(Mode::Dark);
    assert_eq!(seen, (16, 22));
}

const LABELS: &str = include_str!("../testdata/label2713-windows.txt");

/// The colours LibreOffice takes, and the text colours of the dark classes'
/// parts, state by state (label2713.c): light, dark or none as on Windows,
/// and a failure leaves the COLORREF as it was. Its labels are the check
/// box's text, which was black on its dark ground.
fn replay_labels(x64: bool) {
    const WINDOW: u32 = 0x104;
    const BEFORE: u32 = 0x12_3456;
    let mut memory = Sparse::new(if x64 { 8 } else { 4 });
    let mut ctx = program(0, x64);
    let mut dark = false;
    let mut seen = [0; 3];
    for line in LABELS.lines().filter(|l| !l.starts_with('#')) {
        if let Some(round) = line.strip_prefix("== apps light ") {
            dark = round.ends_with("Mode 1");
            theme::set_mode(if dark { Mode::Dark } else { Mode::Light });
            ctx = program(1, x64);
            continue;
        }
        let (asked, answers) = line.split_once(": ").unwrap();
        let words: Vec<&str> = asked.split(' ').collect();
        // (part, state, property, Windows' colour or none)
        let (hwnd, name, questions): (u32, &str, Vec<(u32, u32, u32, Option<u32>)>) = if words[0] == "asked" {
            let (part, state) = words[4].split_once('.').unwrap();
            let (hr, colour) = answers.split_once(' ').unwrap();
            let colour = (hr == "00000000").then(|| u32::from_str_radix(colour, 16).unwrap());
            (if words[2] == "window" { WINDOW } else { 0 }, words[3], vec![(part.parse().unwrap(), state.parse().unwrap(), words[5].parse().unwrap(), colour)])
        } else {
            let part = words[3].parse().unwrap();
            (WINDOW, words[2], answers.split(' ').zip(1..).map(|(colour, state)| (part, state, 3803, u32::from_str_radix(colour, 16).ok())).collect())
        };
        ctx.shared.borrow_mut().uxtheme.window_names.insert(WINDOW, ((name != "-").then(|| name.into()), None));
        for (i, unit) in words[1].encode_utf16().chain([0]).enumerate() {
            memory.write_bytes(0x200 + 2 * i as u32, &unit.to_le_bytes()).unwrap();
        }
        let theme = call(&ctx, &mut memory, "OpenThemeData", &[hwnd, 0x200]);
        for (part, state, property, windows) in questions {
            memory.write_u32(0x400, BEFORE).unwrap();
            let hr = call(&ctx, &mut memory, "GetThemeColor", &[theme, part, state, property, 0x400]);
            let colour = memory.read_u32(0x400).unwrap();
            let what = format!("{line}: {part}.{state} {hr:#x} {colour:06x} (x64 {x64})");
            let level = |c: u32| c >> 8 & 0xFF;
            match windows {
                None => {
                    assert_eq!((hr, colour), (0x8007_0490, BEFORE), "{what}");
                    seen[0] += 1;
                }
                // Black, white and the grounds: OTW's own, as dark or light.
                Some(windows) if !(0x40..0xE0).contains(&level(windows)) => {
                    assert_eq!((hr, level(colour) > 0x80), (0, level(windows) > 0x80), "{what}");
                    seen[1] += 1;
                }
                // A disabled part's grey or a link's blue: neither black
                // nor the white of the others.
                Some(_) => {
                    assert_eq!(hr, 0, "{what}");
                    assert!(!dark || (0x40..0xE0).contains(&level(colour)), "{what}");
                    seen[2] += 1;
                }
            }
        }
    }
    theme::set_mode(Mode::Dark);
    assert_eq!(seen, [18, 51, 12]);
}

#[test]
fn a_32_bit_program_in_the_dark_mode_is_given_light_labels() {
    replay_labels(false);
}

#[test]
fn a_64_bit_program_in_the_dark_mode_is_given_light_labels() {
    replay_labels(true);
}

/// The dark check box's label as DrawThemeText writes it, and its box as it
/// was: light text (dimmed when disabled), the light program's black.
#[test]
fn a_dark_check_boxs_label_is_light_and_its_box_is_as_it_was() {
    let dark = theme_in_list("Button", Some("Explorer"), true).unwrap();
    let light = theme_in_list("Button", Some("Explorer"), false).unwrap();
    assert_eq!((dark.name(), light.name()), ("DarkMode_Explorer::BUTTON", "BUTTON"));
    let level = |c: gfx::Rgb| c >> 8 & 0xFF;
    for state in 1..=8 {
        let (d, l) = (part_look(dark, 3, state).unwrap(), part_look(light, 3, state).unwrap());
        assert!(level(d.text) > 0x80 && level(l.text) < 0x80, "{state}: {:06x} {:06x}", d.text, l.text);
        assert_eq!(Look { text: l.text, ..d }, l, "{state}");
    }
    let text = |state| level(part_look(dark, 3, state).unwrap().text);
    assert!(text(4) < text(1) && text(8) < text(5), "disabled: dimmed");
}

/// DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE) as the probe's
/// last lines have it: size, window, value => result.
#[test]
fn a_dark_frame_is_asked_for_and_told_as_on_windows() {
    use crate::win32::GuestWindow;
    for x64 in [false, true] {
        let ctx = program(1, x64);
        for (hwnd, style) in [(0x100, 0), (0x200, 0x4000_0000)] {
            ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, style, ..Default::default() });
        }
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        let mut dwm = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "dwmapi.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value;
        for attribute in [19, 20] {
            memory.write_u32(0x400, 1).unwrap();
            for (hwnd, value, size, result) in [(0x100, 0x400, 4, 0), (0x100, 0x400, 1, 0x8007_0057), (0x100, 0x400, 8, 0), (0x100, 0x400, 0, 0x8007_0057), (0, 0x400, 4, 0x8007_0006), (0x100, 0, 4, 0x8007_0057), (0x200, 0x400, 4, 0x8007_0006)] {
                assert_eq!(dwm(&mut memory, "DwmSetWindowAttribute", &[hwnd, attribute, value, size]), result, "{attribute} {hwnd:#x} {value:#x} {size}");
            }
            memory.write_u32(0x400, 0x55).unwrap();
            assert_eq!(dwm(&mut memory, "DwmGetWindowAttribute", &[0x100, attribute, 0x400, 4]), 0);
            assert_eq!(memory.read_u32(0x400), Some(1));
        }
    }
}

#[test]
fn a_32_bit_program_in_the_dark_mode_is_given_the_themes_windows_gives() {
    replay(false);
}

#[test]
fn a_64_bit_program_in_the_dark_mode_is_given_the_themes_windows_gives() {
    replay(true);
}
