//! The menu colours a program is answered belong together (#2654): VLC's
//! menus (Qt 5) had COLOR_MENUTEXT, near white in the dark look, on a
//! ground of COLOR_BTNFACE, f0f0f0. Against Windows Server 2025's answers,
//! `testdata/menu2654-windows.txt` (`scripts/windows-oracle/menu2654.c`,
//! run 52440826436). OTW's parts are in its own look's two palettes; what
//! is replayed is which of them a program gets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::look::{look, menu_look, Class, Glyph};
use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::theme::{self, Mode, Palette, DARK, LIGHT};

const KEPT: &str = include_str!("../testdata/menu2654-windows.txt");

const PLAIN: u32 = 0x100;
const ALLOWED: u32 = 0x104;
const EXPLORER: u32 = 0x108;
const NAMED: u32 = 0x10C;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// A program that called SetPreferredAppMode(`mode`), with the probe's
/// windows: a plain one, one allowed dark, two with a theme name.
fn program(mode: u32) -> ApiContext {
    let ctx = ApiContext::default();
    {
        let state = &mut ctx.shared.borrow_mut().uxtheme;
        state.app_mode = mode;
        state.dark_windows.insert(ALLOWED);
        state.window_names.insert(EXPLORER, (Some("DarkMode_Explorer".into()), None));
        state.window_names.insert(NAMED, (Some("DarkMode".into()), None));
    }
    ctx
}

fn open(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32) -> Theme {
    for (i, unit) in "MENU\0".encode_utf16().enumerate() {
        memory.write_bytes(0x100 + 2 * i as u32, &unit.to_le_bytes()).unwrap();
    }
    theme_of(call(ctx, memory, "UxTheme.dll", "OpenThemeData", &[hwnd, 0x100])).expect("the MENU theme opens")
}

/// The popup parts of `theme` are all `palette`'s: the ground, the items'
/// texts, the highlight, the border, separators, arrows and check marks.
fn popup_is(theme: Theme, palette: &Palette, what: &str) {
    let part = |part, state| part_look(theme, part, state).unwrap();
    assert_eq!(part(9, 1).fill, Some(palette.surface), "{what}: the ground");
    assert_eq!(part(10, 1).border, Some(palette.border), "{what}: the border");
    assert_eq!((part(14, 1).fill, part(14, 1).text), (None, palette.text), "{what}: an item");
    assert_eq!((part(14, 2).fill, part(14, 2).text), (Some(palette.menu_hot), palette.text), "{what}: highlighted");
    assert_eq!(part(14, 3).text, palette.text_disabled, "{what}: disabled");
    assert_eq!((part(14, 4).fill, part(14, 4).text), (Some(palette.menu_hot), palette.text_disabled), "{what}: disabled, highlighted");
    assert_eq!((part(11, 1).glyph, part(11, 1).glyph_color), (Glyph::Check, palette.text), "{what}: a check mark");
    assert_eq!((part(11, 4).glyph, part(11, 4).glyph_color), (Glyph::Dot, palette.text_disabled), "{what}: a disabled bullet");
    assert_eq!((part(15, 1).glyph, part(15, 1).glyph_color), (Glyph::Separator(false), palette.border), "{what}: a separator");
    assert_eq!((part(16, 1).glyph, part(16, 1).glyph_color), (Glyph::Chevron(3), palette.text), "{what}: an arrow");
    assert_eq!(part(16, 2).glyph_color, palette.text_disabled, "{what}: a disabled arrow");
    assert_eq!(theme_color(theme, 14, 1, tmt::TEXTCOLOR), Some(palette.text), "{what}: GetThemeColor");
}

#[test]
fn the_menu_colours_are_windows_in_the_dark_and_the_light_look() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    for mode in [Mode::Dark, Mode::Light] {
        theme::set_mode(mode);
        let mut seen = 0;
        for line in KEPT.lines().filter_map(|l| l.strip_prefix("sys ")) {
            let words: Vec<&str> = line.split(' ').collect();
            let index: u32 = words[0].parse().unwrap();
            let windows = |word: usize| colorref(u32::from_str_radix(words[word], 16).unwrap());
            assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetSysColor", &[index]), windows(1), "{mode:?}: {line}");
            assert_eq!(call(&ctx, &mut memory, "UxTheme.dll", "GetThemeSysColor", &[handle(Class::Menu), index]), windows(3), "{mode:?}: {line}");
            seen += 1;
        }
        assert_eq!(seen, 6);
    }
    theme::set_mode(Mode::Dark);
}

/// Every round of the probe: the theme is dark where Windows' item has
/// white text, else light, and whole either way.
#[test]
fn the_menu_theme_is_dark_only_for_a_program_that_asked() {
    let mut memory = Sparse::new(4);
    let mut ctx = program(0);
    let mut seen = (0, 0);
    for line in KEPT.lines() {
        if let Some(round) = line.strip_prefix("== apps light ") {
            let (light, mode) = round.split_once(": ").unwrap().0.split_once(" mode ").unwrap();
            theme::set_mode(if light == "1" { Mode::Light } else { Mode::Dark });
            ctx = program(mode.parse().unwrap_or(0));
            continue;
        }
        let Some((how, rest)) = line.trim_start().split_once(" part 14.1 text ") else { continue };
        let hwnd = match how {
            "no-window" => 0,
            "plain" => PLAIN,
            "allowed" => ALLOWED,
            "set-DarkMode_Explorer" => EXPLORER,
            "set-DarkMode" => NAMED,
            _ => panic!("{line}"),
        };
        let dark = rest.starts_with("ffffff");
        popup_is(open(&ctx, &mut memory, hwnd), if dark { &DARK } else { &LIGHT }, line);
        if dark { seen.0 += 1 } else { seen.1 += 1 }
    }
    theme::set_mode(Mode::Dark);
    assert_eq!(seen, (14, 26));
}

/// The bar's parts are light in both themes (`DarkMode::MENU`'s are on
/// Windows, theme488b), ground and text together.
#[test]
fn the_menu_bars_parts_are_light_in_both_themes() {
    for theme in [Theme::from(Class::Menu), Theme::variant("DarkMode", Class::Menu).unwrap()] {
        assert_eq!(part_look(theme, 7, 1).unwrap().fill, Some(LIGHT.surface));
        for (state, fill, text) in [(1, None, LIGHT.text), (2, Some(LIGHT.menu_hot), LIGHT.text), (3, Some(LIGHT.menu_hot), LIGHT.text), (4, None, LIGHT.text_disabled)] {
            let item = part_look(theme, 8, state).unwrap();
            assert_eq!((item.fill, item.text), (fill, text), "{} {state}", theme.name());
        }
    }
    assert_eq!(look(Class::Menu, 14, 1), menu_look(&LIGHT, 14, 1));
}
