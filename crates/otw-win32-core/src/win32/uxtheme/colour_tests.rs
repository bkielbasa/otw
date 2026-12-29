//! GetThemeColor's colours beside the measured roles (#2768): the hint
//! colours, and the parts whose text must be readable on what is drawn.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const HINTS: &str = include_str!("../testdata/theme2768-windows.txt");

/// GetThemeColor: its result and the COLORREF, 0x123456 before the call.
fn colour(theme: Theme, part: u32, state: u32, property: u32) -> (u32, u32) {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    memory.write_u32(0x400, 0x12_3456).unwrap();
    let hr = call(&ctx, &mut memory, "UxTheme.dll", "GetThemeColor", &[theme.handle(), part, state, property, 0x400]);
    (hr, memory.read_u32(0x400).unwrap())
}

fn named(name: &str) -> Theme {
    match name.split_once("::") {
        Some((app, class)) => Theme::variant(app, Class::named(class).unwrap()).unwrap_or_else(|| panic!("{name}")),
        None => Class::named(name).unwrap().into(),
    }
}

/// Every part of every class and sub-application class has the hints it
/// has on Windows (theme2768.c), and no text or glyph hint.
#[test]
fn a_part_has_the_hint_colours_windows_gives_it() {
    // (class, the parts named with their fill, border and accent hints)
    let mut classes: Vec<(String, Vec<(u32, [bool; 3])>)> = Vec::new();
    for line in HINTS.lines().filter(|l| !l.starts_with('#')) {
        let mut words = line.split(' ');
        match words.next().unwrap() {
            "none" => classes.extend(words.map(|name| (name.into(), vec![(0, [false; 3])]))),
            "as" => {
                let base = words.next().unwrap();
                let parts = classes.iter().find(|(name, _)| name == base).unwrap().1.clone();
                classes.extend(words.map(|app| (format!("{app}::{base}"), parts.clone())));
            }
            name => {
                let parts = words.map(|word| {
                    let (part, hints) = word.split_once('=').unwrap();
                    let mut hints = hints.split('/').map(|hint| hint != "-");
                    (part.parse().unwrap(), core::array::from_fn(|_| hints.next().unwrap()))
                });
                classes.push((name.into(), parts.collect()));
            }
        }
    }
    assert_eq!(classes.len(), look::CLASSES.len() + subapps::VARIANTS.len());
    for (name, parts) in &classes {
        let theme = named(name);
        for part in 0..=45 {
            let want = parts.iter().find(|(p, _)| *p == part).unwrap_or(&parts[0]).1;
            for state in [0, 1, 4] {
                for (property, want) in [(tmt::FILLCOLORHINT, want[0]), (tmt::BORDERCOLORHINT, want[1]), (tmt::ACCENTCOLORHINT, want[2]), (tmt::TEXTCOLORHINT, false), (tmt::GLYPHTEXTCOLOR, false)] {
                    let (hr, colour) = colour(theme, part, state, property);
                    let what = format!("{name} {part}.{state} {property}");
                    if want {
                        assert_eq!(hr, S_OK, "{what}");
                    } else {
                        assert_eq!((hr, colour), (E_PROP_ID_UNSUPPORTED, 0x12_3456), "{what}");
                    }
                }
            }
        }
    }
}

/// Each text colour of a dark-mode tooltip is light, its close button's
/// (part 5) too, whichever look OTW is in; a plain tooltip is in the
/// palette in use, also for a theme opened before high contrast came on.
#[test]
fn a_tooltips_text_is_readable_on_its_ground() {
    use crate::win32::{access, theme};
    let dark = named("DarkMode_Explorer::TOOLTIP");
    for mode in [theme::Mode::Light, theme::Mode::Dark] {
        theme::set_mode(mode);
        for part in 1..=7 {
            let (hr, colour) = colour(dark, part, 1, tmt::TEXTCOLOR);
            assert!(hr == S_OK && colour >> 8 & 0xFF > 0xC0, "part {part}: {hr:#x} {colour:06x}");
        }
    }
    access::set(access::current().with_high_contrast(true));
    let look = part_look(Class::Tooltip, 1, 1).unwrap();
    let palette = theme::palette();
    access::set(access::current().with_high_contrast(false));
    assert_eq!((look.fill, look.border, look.text), (Some(palette.surface), Some(palette.border), palette.text));
    assert_ne!(palette.surface, theme::DARK.surface);
}

/// COMBOBOX's part 9 has white text in state 2 (selected), on Windows'
/// accent: the fill it answers and draws is the accent, not a light face.
#[test]
fn a_selected_combo_box_item_has_its_white_text_on_the_accent() {
    for name in ["COMBOBOX", "CFD::COMBOBOX"] {
        let accent = gfx::rgb_to_colorref(crate::win32::theme::accent_strong());
        assert_eq!(colour(named(name), 9, 2, tmt::TEXTCOLOR), (S_OK, 0xFF_FFFF), "{name}");
        assert_eq!(colour(named(name), 9, 2, tmt::FILLCOLOR), (S_OK, accent), "{name}");
        let drawn = part_look(named(name), 9, 2).unwrap();
        assert_eq!((drawn.fill, drawn.text), (Some(crate::win32::theme::accent_strong()), look::FIELD), "{name}");
        assert_eq!(part_look(named(name), 9, 1).unwrap().fill, Some(look::FIELD), "{name}: not selected");
    }
}

/// TOOLBAR's parts 8 to 40 are the bar's plain face on Windows whatever
/// the state (theme488: #F0F0F0, theme488b: #383838 dark), not hot or
/// checked buttons: a checked one kept its light blue in the dark look,
/// under light text.
#[test]
fn a_toolbars_other_parts_are_its_plain_face_in_every_state() {
    let level = |c: gfx::Rgb| c >> 8 & 0xFF;
    for part in [8, 24, 40] {
        for state in 1..=8 {
            let light = part_look(Class::Toolbar, part, state).unwrap();
            assert_eq!((light.fill, light.border), (Some(look::FACE_DISABLED), None), "{part}.{state}");
            let dark = part_look(named("DarkMode::TOOLBAR"), part, state).unwrap();
            assert!(level(dark.fill.unwrap()) < 0x60 && level(dark.text) > 0x80, "{part}.{state}: {dark:?}");
        }
    }
}

/// wxWidgets 3.2's notebook asks the TAB body (part 10) for its fill hint
/// and, refused, colours its pages as the grey dialog, not as the light
/// pane around them.
#[test]
fn a_tab_bodys_fill_hint_is_what_the_pane_is_drawn_with() {
    let pane = part_look(Class::Tab, 9, 1).unwrap().fill.unwrap();
    assert_eq!(colour(Class::Tab.into(), 10, 1, tmt::FILLCOLORHINT), (S_OK, gfx::rgb_to_colorref(pane)));
}
