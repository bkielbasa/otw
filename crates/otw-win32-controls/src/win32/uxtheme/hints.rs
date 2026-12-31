//! Which parts of Windows' visual style have the hint colours programs
//! ask GetThemeColor for (TMT_FILLCOLORHINT, TMT_BORDERCOLORHINT,
//! TMT_ACCENTCOLORHINT), for parts Windows draws from images (#2768;
//! scripts/windows-oracle/theme2768.c, Windows Server 2025, 2022 the same
//! but for MENU's part 10 and a class it has not). wxWidgets 3.2 colours a
//! notebook's pages by the TAB body's. No part has a TMT_TEXTCOLORHINT or
//! a TMT_GLYPHTEXTCOLOR, and no part's answer depends on the state.

/// The part has a TMT_FILLCOLORHINT, a TMT_BORDERCOLORHINT, a
/// TMT_ACCENTCOLORHINT.
pub const FILL: u8 = 1;
pub const BORDER: u8 = 2;
pub const ACCENT: u8 = 4;

const F: u8 = FILL;
const B: u8 = BORDER;
const A: u8 = ACCENT;

/// The parts of each class. Part 0, the class itself, is what every part
/// not named answers. A class not here has none; a sub-application's
/// class not here answers as its base class.
#[rustfmt::skip]
const HINTS: &[(&str, &[(u8, u8)])] = &[
    ("BUTTON", &[(0, 0), (1, F | B | A), (2, F | B | A), (3, F | B | A), (4, B), (6, F | A)]),
    ("EDIT", &[(0, F | B)]),
    ("SCROLLBAR", &[(0, 0), (1, F | B), (2, F | B), (3, F | B), (4, F), (5, F), (6, F), (7, F), (10, F)]),
    ("TAB", &[(0, 0), (1, F | B | A), (9, F | B), (10, F), (11, F)]),
    ("PROGRESS", &[(0, F | B)]),
    ("TOOLBAR", &[(0, 0), (1, F | B), (2, F | B), (3, F | B), (4, F | B), (5, F)]),
    ("REBAR", &[(0, F)]),
    ("HEADER", &[(0, 0), (1, F | A), (5, F | A), (7, F | A)]),
    ("LISTVIEW", &[(0, 0), (6, F | A)]),
    ("TREEVIEW", &[(0, F | B | A)]),
    ("COMBOBOX", &[(0, B), (1, F | B), (5, F | B), (6, F | B), (7, F | B)]),
    ("STATUS", &[(0, F)]),
    ("SPIN", &[(0, 0), (1, F | B), (2, F | B), (3, F | B), (4, F | B)]),
    ("TRACKBAR", &[(0, 0), (1, F | B), (3, F | B | A)]),
    ("WINDOW", &[(0, 0), (1, F | B), (3, F), (5, F), (15, F | B), (17, F | B), (18, F | B), (20, F | B), (21, F | B), (22, F | B), (23, F | B)]),
    ("TOOLTIP", &[(0, 0), (3, F | B)]),
    ("LISTBOX", &[(0, F | B | A)]),
    ("MENU", &[(0, 0), (7, F), (9, F), (10, F), (13, F)]),
    ("AEROWIZARD", &[(0, 0), (2, F), (3, F)]),
    ("EXPLORERBAR", &[(0, 0), (1, F), (2, F | A), (3, F), (4, F | B), (6, F | B), (7, F | B), (8, F), (9, F), (10, F | B), (11, F | B)]),
    ("FLYOUT", &[(0, 0), (6, F), (7, F)]),
    ("DATEPICKER", &[(0, 0), (3, F | B)]),
    ("CONTROLPANEL", &[(0, 0), (1, F), (2, F), (12, F), (13, F), (16, F), (17, F), (18, F)]),
    ("DRAGDROP", &[(0, 0), (1, F | B), (2, F | B), (3, F | B), (4, F | B), (5, F | B), (6, F | B)]),
    ("STARTPANEL", &[(0, 0), (1, F), (3, F), (4, F), (6, F), (8, F), (12, F | B | A), (17, F), (19, F | B)]),
    ("TASKBAND", &[(0, 0), (2, F | A), (3, F | A)]),
    ("TASKBAR", &[(0, 0), (1, F), (2, F), (3, F), (4, F), (5, F), (6, F), (7, F), (8, F)]),
    ("Explorer::TREEVIEW", &[(0, 0)]),
    ("DarkMode_Explorer::TREEVIEW", &[(0, 0)]),
    ("Placesbar::TOOLBAR", &[(0, F), (1, F | B)]),
    ("TaskBar::TOOLBAR", &[(0, 0), (1, F), (2, F)]),
    ("TaskBar::REBAR", &[(0, 0), (1, F), (2, F), (4, F), (5, F)]),
    ("StartMenu::TOOLBAR", &[(0, F | A)]),
    ("DarkMode_DarkTheme::LISTVIEW", &[(0, F | A)]),
];

/// Whether `part` of `class` (`TAB`, `Explorer::TREEVIEW`) has `hint`
/// ([`FILL`], [`BORDER`] or [`ACCENT`]).
pub fn has(class: &str, part: i32, hint: u8) -> bool {
    let parts = |name: &str| HINTS.iter().find(|(class, _)| *class == name).map(|(_, parts)| *parts);
    let base = class.rsplit("::").next().unwrap_or(class);
    let Some(parts) = parts(class).or_else(|| parts(base)) else { return false };
    let of = |part: i32| parts.iter().find(|(p, _)| i32::from(*p) == part).map(|(_, hints)| *hints);
    of(part).or_else(|| of(0)).is_some_and(|hints| hints & hint != 0)
}
