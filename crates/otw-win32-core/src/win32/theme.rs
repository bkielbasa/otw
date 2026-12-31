//! OTW's look: flat and minimal, dark or light (#552: the user's choice,
//! a [`Palette`] chosen with [`set_mode`], kept where Windows keeps it and
//! told to programs as Windows tells them). The taskbar, the shell's own
//! windows, window frames, menus and scroll bars share these colours
//! (each a function of the palette in use) and drawing helpers; the system colour table (`gdi::sys_color`) takes its
//! caption, menu and highlight colours from here too, so programs that ask
//! for system colours match. Programs' client areas stay light (window
//! and button faces), so text they draw in the default black stays
//! readable, and so do their scroll bars ([`bars`], #2252): the shell's
//! own bars have the palette in use.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::{Rect, Rgb};
use crate::win32::user::Painter;

pub use crate::win32::theme_state::*;

/// Which of the two looks the system has: the user's choice in
/// Personalisation (or the quick settings' Dark mode tile), kept as
/// Windows keeps it (`AppsUseLightTheme` and `SystemUsesLightTheme`, see
/// [`PERSONALIZE`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Dark,
    Light,
}

/// Every colour the shell, window frames, menus and scroll bars draw
/// with. Each text colour is chosen against each surface it is drawn on
/// to pass WCAG AA (4.5:1; [`Palette::text_pairs`] lists them and the
/// tests check both palettes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub mode: Mode,
    /// The taskbar.
    pub taskbar: Rgb,
    /// A taskbar button for the window in use, or a pressed one.
    pub taskbar_active: Rgb,
    /// A taskbar button that flashes (its program wants attention), and
    /// the line under it.
    pub taskbar_flash: Rgb,
    pub taskbar_flash_line: Rgb,
    /// The line along the top of the taskbar.
    pub taskbar_edge: Rgb,
    /// The accent: the active window's outline, the task in use, focus,
    /// links.
    pub accent: Rgb,
    /// The accent as a fill under [`Palette::on_accent`] text (a dialog's
    /// default button, a tile that is on).
    pub accent_strong: Rgb,
    pub on_accent: Rgb,
    /// The desktop: a gradient from `desktop_top` to `desktop`, its
    /// icons' labels (with a black shadow) and their selection.
    pub desktop: Rgb,
    pub desktop_top: Rgb,
    pub desktop_text: Rgb,
    pub desktop_selection: Rgb,
    pub desktop_selection_inactive: Rgb,
    /// Panels: the shell's windows, menus, dialogs.
    pub surface: Rgb,
    /// Content wells: file lists, text fields' surroundings.
    pub well: Rgb,
    /// Raised things on a panel: fields, buttons, a hovered row.
    pub raised: Rgb,
    /// Lines between areas, outlines of panels and fields.
    pub border: Rgb,
    pub text: Rgb,
    pub text_dim: Rgb,
    /// Secondary text on panels and their raised tiles (a tile's state).
    pub text_secondary: Rgb,
    pub text_disabled: Rgb,
    /// The keyboard's focus ring round a panel's item.
    pub ring: Rgb,
    /// A failure, in words too.
    pub error: Rgb,
    /// A warning, in words too (amber).
    pub warning: Rgb,
    /// Something allowed or working, in words too (green).
    pub success: Rgb,
    /// On a selected row: secondary text, the letters a search matched,
    /// and a small button's face.
    pub selection_dim: Rgb,
    pub selection_hit: Rgb,
    pub selection_raised: Rgb,
    /// Text that matters less: another month's days in a calendar (3:1).
    pub faint: Rgb,
    /// A calendar's weekend: its days' numbers, and behind them.
    pub weekend: Rgb,
    pub weekend_face: Rgb,
    /// Selected rows and items (under `text`).
    pub selection: Rgb,
    /// A selection in a window that is not in use.
    pub selection_inactive: Rgb,
    /// A highlighted menu item.
    pub menu_hot: Rgb,
    pub caption_active: Rgb,
    pub caption_inactive: Rgb,
    pub caption_text_active: Rgb,
    pub caption_text_inactive: Rgb,
    /// The outline of a window that is not in use.
    pub frame_inactive: Rgb,
    /// A pressed caption button, and the close button pressed (its glyph
    /// white).
    pub button_pressed: Rgb,
    pub close_pressed: Rgb,
    /// Scroll bars: track, thumb.
    pub scroll_track: Rgb,
    pub scroll_thumb: Rgb,
}

/// OTW's dark look: near-black taskbar, dark grey panels, light text.
pub const DARK: Palette = Palette {
    mode: Mode::Dark,
    taskbar: 0x0B0B0D,
    taskbar_active: 0x2A2A30,
    taskbar_flash: 0x6B4A12,
    taskbar_flash_line: 0xF0A030,
    taskbar_edge: 0x26262B,
    accent: 0x4C8DFF,
    accent_strong: 0x2F6AD0,
    on_accent: 0xFFFFFF,
    desktop: 0x14161B,
    desktop_top: 0x232733,
    desktop_text: 0xE8E8EB,
    desktop_selection: 0x2B3E5E,
    desktop_selection_inactive: 0x262A33,
    surface: 0x1F1F23,
    well: 0x17171A,
    raised: 0x2C2C31,
    border: 0x3A3A41,
    text: 0xE8E8EB,
    text_dim: 0x9D9DA5,
    text_secondary: 0xB4B4BC,
    text_disabled: 0x66666D,
    ring: 0xFFFFFF,
    error: 0xFF8A80,
    warning: 0xF2C46D,
    success: 0x6FD08C,
    selection_dim: 0xD6E2F5,
    selection_hit: 0xFFFFFF,
    selection_raised: 0x3A6AB8,
    faint: 0x80808A,
    weekend: 0xFFB59E,
    weekend_face: 0x27272C,
    selection: 0x2D5AA0,
    selection_inactive: 0x3A3A41,
    menu_hot: 0x3B3B42,
    caption_active: 0x1B1B1F,
    caption_inactive: 0x2B2B30,
    caption_text_active: 0xFFFFFF,
    caption_text_inactive: 0x96969E,
    frame_inactive: 0x45454C,
    button_pressed: 0x45454C,
    close_pressed: 0xD13438,
    scroll_track: 0x202024,
    scroll_thumb: 0x5C5C64,
};

/// OTW's light look: pale grey panels and taskbar, near-black text, a
/// deeper accent; the desktop stays a blue dark enough for white labels.
pub const LIGHT: Palette = Palette {
    mode: Mode::Light,
    taskbar: 0xE9E9EE,
    taskbar_active: 0xD2D2DA,
    taskbar_flash: 0xF8DDAE,
    taskbar_flash_line: 0xC07000,
    taskbar_edge: 0xCDCDD4,
    accent: 0x0F5FC2,
    accent_strong: 0x0F5FC2,
    on_accent: 0xFFFFFF,
    desktop: 0x34507E,
    desktop_top: 0x56739F,
    desktop_text: 0xFFFFFF,
    desktop_selection: 0x24406E,
    desktop_selection_inactive: 0x2E4466,
    surface: 0xF3F3F5,
    well: 0xFFFFFF,
    raised: 0xE6E6EA,
    border: 0xC4C4CC,
    text: 0x1B1B1F,
    text_dim: 0x5A5A63,
    text_secondary: 0x55555D,
    text_disabled: 0x9C9CA4,
    ring: 0x000000,
    error: 0xC42B1C,
    warning: 0x8A5A00,
    success: 0x1E7B34,
    selection_dim: 0x3F4A5C,
    selection_hit: 0x0B4A99,
    selection_raised: 0xA9C6F0,
    faint: 0x7A7A84,
    weekend: 0xB3261E,
    weekend_face: 0xEAEAEE,
    selection: 0xC7DCFA,
    selection_inactive: 0xDCDCE2,
    menu_hot: 0xDCDCE2,
    caption_active: 0xFFFFFF,
    caption_inactive: 0xEDEDF0,
    caption_text_active: 0x1B1B1F,
    caption_text_inactive: 0x5F5F68,
    frame_inactive: 0xB4B4BC,
    button_pressed: 0xCFCFD6,
    close_pressed: 0xD13438,
    scroll_track: 0xEDEDF0,
    scroll_thumb: 0x8A8A93,
};

/// High contrast (#553): Windows' "High Contrast Black" — white text on
/// black, its purple for captions, selections and the hovered item, its
/// cyan for the accent with black on it, its green for what is disabled
/// and its yellow for links and the focus ring (the system colours of
/// `access::HIGH_CONTRAST_COLOURS`, measured). Text passes WCAG AAA
/// (7:1) wherever it is drawn.
pub const HIGH_CONTRAST: Palette = Palette {
    mode: Mode::Dark,
    taskbar: 0x000000,
    taskbar_active: 0x37006E,
    taskbar_flash: 0x37006E,
    taskbar_flash_line: 0xFFFF00,
    taskbar_edge: 0xFFFFFF,
    accent: 0x1AEBFF,
    accent_strong: 0x1AEBFF,
    on_accent: 0x000000,
    desktop: 0x000000,
    desktop_top: 0x000000,
    desktop_text: 0xFFFFFF,
    desktop_selection: 0x37006E,
    desktop_selection_inactive: 0x00002F,
    surface: 0x000000,
    well: 0x000000,
    raised: 0x000000,
    border: 0xFFFFFF,
    text: 0xFFFFFF,
    text_dim: 0xFFFFFF,
    text_secondary: 0xFFFFFF,
    text_disabled: 0x3FF23F,
    ring: 0xFFFF00,
    error: 0xFF8A80,
    warning: 0xFFFF00,
    success: 0x3FF23F,
    selection_dim: 0xFFFFFF,
    selection_hit: 0xFFFF00,
    selection_raised: 0x000000,
    faint: 0xC0C0C0,
    weekend: 0xFFFF00,
    weekend_face: 0x000000,
    selection: 0x37006E,
    selection_inactive: 0x00002F,
    menu_hot: 0x37006E,
    caption_active: 0x37006E,
    caption_inactive: 0x00002F,
    caption_text_active: 0xFFFFFF,
    caption_text_inactive: 0xFFFFFF,
    frame_inactive: 0xC0C0C0,
    button_pressed: 0x37006E,
    close_pressed: 0xB00000,
    scroll_track: 0x000000,
    scroll_thumb: 0xFFFFFF,
};

impl Palette {
    pub const fn of(mode: Mode) -> &'static Palette {
        match mode {
            Mode::Dark => &DARK,
            Mode::Light => &LIGHT,
        }
    }

    /// Every (text, background) pair the shell and the window frames draw
    /// text in, each to pass WCAG AA (4.5:1).
    pub fn text_pairs(&self) -> Vec<(&'static str, Rgb, Rgb)> {
        let mut pairs = Vec::new();
        for bg in [
            self.surface,
            self.well,
            self.raised,
            self.menu_hot,
            self.taskbar,
            self.taskbar_active,
            self.taskbar_flash,
            self.selection,
            self.selection_inactive,
            self.button_pressed,
        ] {
            pairs.push(("text", self.text, bg));
        }
        for bg in [self.surface, self.well, self.raised] {
            pairs.push(("text_dim", self.text_dim, bg));
            pairs.push(("error", self.error, bg));
        }
        pairs.push(("warning", self.warning, self.surface));
        pairs.push(("success", self.success, self.surface));
        pairs.push(("selection_dim", self.selection_dim, self.selection));
        pairs.push(("selection_hit", self.selection_hit, self.selection));
        for bg in [self.surface, self.weekend_face] {
            pairs.push(("weekend", self.weekend, bg));
        }
        for bg in [self.surface, self.well, self.raised, self.menu_hot] {
            pairs.push(("text_secondary", self.text_secondary, bg));
        }
        pairs.push(("accent", self.accent, self.surface));
        pairs.push(("accent", self.accent, self.well));
        pairs.push(("on_accent", self.on_accent, self.accent_strong));
        pairs.push(("caption_text_active", self.caption_text_active, self.caption_active));
        pairs.push(("caption_text_inactive", self.caption_text_inactive, self.caption_inactive));
        for bg in [self.desktop, self.desktop_top, self.desktop_selection, self.desktop_selection_inactive] {
            pairs.push(("desktop_text", self.desktop_text, bg));
        }
        pairs
    }
}

/// Where Windows keeps the user's choice, under the user's key: DWORDs
/// `AppsUseLightTheme` (programs' windows) and `SystemUsesLightTheme`
/// (the taskbar and the shell), 1 for light, 0 for dark.
pub const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
/// What WM_SETTINGCHANGE's lParam names when the choice changes.
pub const IMMERSIVE_COLOR_SET: &str = "ImmersiveColorSet";

/// The look in use (0 dark, 1 light).
static MODE: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    /// Each unit test's own (they run side by side).
    static TEST_MODE: core::cell::Cell<Mode> = const { core::cell::Cell::new(Mode::Dark) };
}

/// The look in use.
pub fn mode() -> Mode {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_MODE.with(|m| m.get());
    }
    if MODE.load(core::sync::atomic::Ordering::Relaxed) == 1 {
        Mode::Light
    } else {
        Mode::Dark
    }
}

/// Use `mode` from now on. Returns whether it changed.
pub fn set_mode(mode: Mode) -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_MODE.with(|m| m.replace(mode)) != mode;
    }
    let value = u8::from(mode == Mode::Light);
    MODE.swap(value, core::sync::atomic::Ordering::Relaxed) != value
}

/// The palette in use: high contrast's when it is on (#553), else the
/// look chosen.
pub fn palette() -> &'static Palette {
    if crate::win32::access::high_contrast() {
        return &HIGH_CONTRAST;
    }
    Palette::of(mode())
}

/// The palette a program's scroll bars are drawn with (#2252): the light
/// one whatever the shell's look is, as its window and button faces stay
/// light; the dark one for a window that asked for dark bars
/// (`user::bar_colours`); high contrast's when it is on.
pub fn bars(dark: bool) -> &'static Palette {
    if crate::win32::access::high_contrast() {
        return &HIGH_CONTRAST;
    }
    if dark {
        &DARK
    } else {
        &LIGHT
    }
}

/// The palette a program that draws its menus itself is answered with
/// (#2654; the MENU theme): the light one, as COLOR_MENU, COLOR_MENUTEXT
/// and the window and button faces are light whatever the shell's look
/// is; the dark one for a MENU theme of a dark-mode application; high
/// contrast's when it is on.
pub fn menus(dark: bool) -> &'static Palette {
    bars(dark)
}

/// The ground and the text of the menus OTW itself draws (menu bars and
/// popups): the look in use's, and not what GetSysColor tells programs
/// (#2654), unless a program set COLOR_MENU or COLOR_MENUTEXT (#2261).
pub fn own_menu() -> (Rgb, Rgb) {
    let set = crate::win32::user::session_small::colour;
    (set(4).unwrap_or_else(surface), set(7).unwrap_or_else(text))
}

macro_rules! colours {
    ($($name:ident),* $(,)?) => {
        $(
            #[doc = concat!("The palette in use's `", stringify!($name), "`.")]
            pub fn $name() -> Rgb {
                palette().$name
            }
        )*
    };
}

colours!(
    taskbar, taskbar_active, taskbar_flash, taskbar_flash_line, taskbar_edge, accent, accent_strong, on_accent, desktop,
    desktop_top, desktop_text, desktop_selection, desktop_selection_inactive, surface, well, raised, border, text, text_dim,
    text_secondary, text_disabled, ring, error, warning, success, selection_dim, selection_hit, selection_raised, faint, weekend, weekend_face, selection, selection_inactive, menu_hot, caption_active, caption_inactive,
    caption_text_active, caption_text_inactive, frame_inactive, button_pressed, close_pressed, scroll_track, scroll_thumb,
);

/// The user's choice as kept under `hkcu` (the user's key): light when
/// `SystemUsesLightTheme` is 1; dark when it is 0 or not there (OTW's
/// look before there was a choice).
pub fn saved(hkcu: &str) -> Mode {
    let key = alloc::format!("{hkcu}\\{PERSONALIZE}");
    match crate::win32::registry::query(&key, "SystemUsesLightTheme") {
        Some((_, data)) if data.get(..4).is_some_and(|d| d != [0, 0, 0, 0]) => Mode::Light,
        _ => Mode::Dark,
    }
}

/// Keep `mode` as the user's choice under `hkcu`: both values, as
/// Windows' Settings writes them (REG_DWORD 1 light, 0 dark).
pub fn save(hkcu: &str, mode: Mode) {
    use crate::win32::registry;
    let key = alloc::format!("{hkcu}\\{PERSONALIZE}");
    let light = u32::from(mode == Mode::Light).to_le_bytes();
    registry::set(&key, "AppsUseLightTheme", REG_DWORD, &light);
    registry::set(&key, "SystemUsesLightTheme", REG_DWORD, &light);
    registry::flush();
}

const REG_DWORD: u32 = 4;

/// The DWM's colorization colour (0xAARRGGBB, what
/// DwmGetColorizationColor answers and WM_DWMCOLORIZATIONCOLORCHANGED
/// carries) for the accent in use. Windows derives it from the user's
/// `ColorizationColor`: on Server 2022 and 2025 (scripts/windows-oracle/
/// theme488.c) accents 0078D7 and 0078D4 gave E3006FC7 and E3006FC4,
/// each channel scaled by 237/256 under an alpha of E3, as here.
pub fn colorization_color() -> u32 {
    colorization_of(accent())
}

/// The colorization colour of an accent.
pub fn colorization_of(accent: Rgb) -> u32 {
    let scale = |shift: u32| ((accent >> shift) & 0xFF) * 237 / 256;
    COLORIZATION_ALPHA << 24 | scale(16) << 16 | scale(8) << 8 | scale(0)
}

const COLORIZATION_ALPHA: u32 = 0xE3;

pub const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;

/// The messages that tell `targets` (top-level windows, each with its
/// process) the look changed, as Windows tells them (theme552.c and
/// theme488.c on Server 2022): WM_SETTINGCHANGE, wParam 0, lParam the
/// Unicode text "ImmersiveColorSet" (copied into each receiver; an ANSI
/// window gets it converted), then WM_DWMCOLORIZATIONCOLORCHANGED,
/// wParam the [`colorization_color`], lParam 1 (opaque blend), all as
/// notifications (nobody is waited for). (Windows sends each pair two or
/// three times; once tells as much.)
pub fn change_messages(targets: &[(u32, u32)]) -> Vec<(u32, crate::win32::xmsg::Message)> {
    use crate::win32::xmsg;
    let mut text: Vec<u8> = IMMERSIVE_COLOR_SET.encode_utf16().flat_map(u16::to_le_bytes).collect();
    text.extend_from_slice(&[0, 0]);
    let colorization = colorization_color();
    targets
        .iter()
        .flat_map(|&(hwnd, pid)| {
            let message = xmsg::Message {
                id: 0,
                high: (0, 0),
                from: 0,
                thread: 0,
                hwnd,
                message: WM_SETTINGCHANGE,
                wparam: 0,
                // (Any value but 0: the receiver points it at its copy.)
                lparam: 1,
                wide: true,
                kind: xmsg::Kind::Notify,
                data: Some(text.clone()),
            };
            let colour = xmsg::Message {
                message: WM_DWMCOLORIZATIONCOLORCHANGED,
                wparam: colorization,
                lparam: 1,
                data: None,
                ..message.clone()
            };
            [(pid, message), (pid, colour)]
        })
        .collect()
}

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    /// What a unit test's changes would have told programs (they share
    /// the system's windows with the other tests): the broadcasts.
    static TEST_BROADCASTS: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

/// How many times this unit test's thread told programs of a change.
#[cfg(any(test, feature = "testing"))]
pub fn test_broadcasts() -> u32 {
    TEST_BROADCASTS.with(|b| b.get())
}

/// Tell every running program's top-level windows that the look changed
/// ([`change_messages`]), so programs that follow it switch at once.
pub fn broadcast_change() {
    use crate::win32::{kobj, xmsg};
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_BROADCASTS.with(|b| b.set(b.get() + 1));
    }
    let targets = kobj::with(|k| k.broadcast_targets(0, false));
    for (pid, message) in change_messages(&targets) {
        xmsg::deliver_to(pid, message);
    }
}

pub const WM_SETTINGCHANGE: u32 = 0x001A;

/// Whether a message another process sent is the system's word that the
/// look changed ([`change_messages`]).
pub fn is_change(message: &crate::win32::xmsg::Message) -> bool {
    message.message == WM_SETTINGCHANGE
        && message.from == 0
        && message.data.as_deref().is_some_and(|data| {
            let text: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&text) == IMMERSIVE_COLOR_SET
        })
}

/// The look changed: every window's frame, caption and menu bar (drawn
/// in the palette) is drawn again.
pub fn frames_follow(gui: &mut crate::win32::GuiState) {
    for window in &mut gui.windows {
        window.nc_dirty = true;
    }
    gui.mark_dirty();
}

/// Switch the whole system to `mode` for the user `hkcu`: the palette,
/// the registry, and every program told. Returns whether it changed.
pub fn apply(hkcu: &str, mode: Mode) -> bool {
    let changed = set_mode(mode);
    save(hkcu, mode);
    if changed {
        broadcast_change();
    }
    changed
}

/// The desktop's colour at row `y` of a screen `height` rows tall: a quiet
/// gradient from the palette's `desktop_top` at the top to its `desktop`
/// at the bottom.
pub fn desktop_shade(y: i32, height: i32) -> Rgb {
    let (top, bottom) = (desktop_top(), desktop());
    let t = y.clamp(0, height.max(1)) as u32;
    let h = height.max(1) as u32;
    let channel = |shift: u32| {
        let a = (top >> shift) & 0xFF;
        let b = (bottom >> shift) & 0xFF;
        (a * (h - t) + b * t) / h
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

/// Caption colour of an active or inactive window.
pub fn caption(active: bool) -> Rgb {
    if active {
        caption_active()
    } else {
        caption_inactive()
    }
}

pub fn caption_text(active: bool) -> Rgb {
    if active {
        caption_text_active()
    } else {
        caption_text_inactive()
    }
}

/// The one-pixel outline round a window: the accent while it is in use.
pub fn frame_outline(active: bool) -> Rgb {
    if active {
        accent()
    } else {
        frame_inactive()
    }
}

/// A one-pixel outline just inside `rect`.
pub fn outline(p: &mut Painter<'_>, rect: Rect, color: Rgb) {
    if rect.width() <= 0 || rect.height() <= 0 {
        return;
    }
    // Zoomed (#1802): one screen pixel all round, not one or two.
    if p.zoom.active() {
        let rect = p.zoom.rect(rect);
        return p.unzoomed(|p| outline(p, rect, color));
    }
    p.hline(rect.left, rect.right, rect.top, color);
    p.hline(rect.left, rect.right, rect.bottom - 1, color);
    p.vline(rect.left, rect.top, rect.bottom, color);
    p.vline(rect.right - 1, rect.top, rect.bottom, color);
}

/// Fill `rect` with its corners cut by `radius` pixels (a rounded box
/// without blending: the corners keep what was under them).
pub fn rounded(p: &mut Painter<'_>, rect: Rect, radius: i32, color: Rgb) {
    if p.zoom.active() {
        let (rect, radius) = (p.zoom.rect(rect), p.zoom.size(radius));
        return p.unzoomed(|p| rounded(p, rect, radius, color));
    }
    let radius = radius.min(rect.height() / 2).min(rect.width() / 2).max(0);
    for row in 0..rect.height() {
        let from_edge = row.min(rect.height() - 1 - row);
        let inset = corner_inset(radius, from_edge);
        p.hline(
            rect.left + inset,
            rect.right - inset,
            rect.top + row,
            color,
        );
    }
}

/// How far a row `from_edge` pixels from the top (or bottom) of a box with
/// rounded corners of `radius` starts inside its side.
pub fn corner_inset(radius: i32, from_edge: i32) -> i32 {
    if from_edge >= radius {
        return 0;
    }
    // Distance from the corner circle's centre to this row.
    let dy = radius - from_edge;
    let mut dx = 0;
    while dx * dx + dy * dy < radius * radius + radius / 2 {
        dx += 1;
    }
    (radius - dx + 1).clamp(0, radius)
}

/// A rounded outline: `rounded` in the border colour with the inside
/// filled again.
pub fn rounded_box(p: &mut Painter<'_>, rect: Rect, radius: i32, fill: Rgb, border: Rgb) {
    // Zoomed (#1802): a border one screen pixel wide all round.
    if p.zoom.active() {
        let (rect, radius) = (p.zoom.rect(rect), p.zoom.size(radius));
        return p.unzoomed(|p| rounded_box(p, rect, radius, fill, border));
    }
    rounded(p, rect, radius, border);
    rounded(p, rect.inflate(-1, -1), (radius - 1).max(0), fill);
}

/// A small chevron centred on (cx, cy): 0 up, 1 down, 2 left, 3 right.
pub fn chevron(p: &mut Painter<'_>, cx: i32, cy: i32, direction: u8, color: Rgb) {
    for i in 0..4 {
        match direction {
            0 => {
                p.pixel(cx - i, cy - 1 + i, color);
                p.pixel(cx + i, cy - 1 + i, color);
            }
            1 => {
                p.pixel(cx - i, cy + 1 - i, color);
                p.pixel(cx + i, cy + 1 - i, color);
            }
            2 => {
                p.pixel(cx - 1 + i, cy - i, color);
                p.pixel(cx - 1 + i, cy + i, color);
            }
            _ => {
                p.pixel(cx + 1 - i, cy - i, color);
                p.pixel(cx + 1 - i, cy + i, color);
            }
        }
    }
}

/// Glyphs of caption buttons.
pub const GLYPH_CLOSE: u8 = 0;
pub const GLYPH_MAXIMIZE: u8 = 1;
pub const GLYPH_MINIMIZE: u8 = 2;
pub const GLYPH_RESTORE: u8 = 3;
/// The help button's question mark (WS_EX_CONTEXTHELP, #896).
pub const GLYPH_HELP: u8 = 4;

/// A flat caption button: no face of its own, the glyph drawn in thin
/// lines; pressed, it lights up (red for close).
pub fn caption_button(p: &mut Painter<'_>, rect: Rect, glyph: u8, active: bool, pressed: bool) {
    if p.zoom.active() {
        let rect = p.zoom.rect(rect);
        return p.unzoomed(|p| caption_button(p, rect, glyph, active, pressed));
    }
    let background = match (pressed, glyph) {
        (true, GLYPH_CLOSE) => close_pressed(),
        (true, _) => button_pressed(),
        _ => caption(active),
    };
    p.fill(rect, background);
    let color = match (pressed, glyph) {
        // White on the red, in either look.
        (true, GLYPH_CLOSE) => 0xFFFFFF,
        (true, _) => caption_text_active(),
        _ => caption_text(active),
    };
    // 9 pixels up to a 100 % button (SM_CYSIZE 22, 26 at most), and as
    // much larger as the button is at a larger scale (#1802).
    let size = (rect.height() - 8).clamp(5, (rect.height() * 9 / 24).max(9)) | 1;
    let half = size / 2;
    let cx = rect.left + rect.width() / 2;
    let cy = rect.top + rect.height() / 2;
    match glyph {
        GLYPH_CLOSE => {
            for i in 0..size {
                p.pixel(cx - half + i, cy - half + i, color);
                p.pixel(cx + half - i, cy - half + i, color);
            }
        }
        GLYPH_MAXIMIZE => outline(
            p,
            Rect::new(cx - half, cy - half, cx + half + 1, cy + half + 1),
            color,
        ),
        GLYPH_MINIMIZE => p.hline(cx - half, cx + half + 1, cy, color),
        GLYPH_HELP => {
            // A question mark: a hook over a stem, and a dot.
            const MARK: [&str; 7] = [".###.", "#...#", "....#", "...#.", "..#..", ".....", "..#.."];
            for (row, line) in MARK.iter().enumerate() {
                for (column, cell) in line.bytes().enumerate() {
                    if cell == b'#' {
                        p.pixel(cx - 2 + column as i32, cy - 3 + row as i32, color);
                    }
                }
            }
        }
        _ => {
            // Restore: a square with another behind it.
            let front = Rect::new(cx - half, cy - half + 2, cx + half - 1, cy + half + 1);
            outline(p, front, color);
            p.hline(front.left + 2, front.right + 2, front.top - 2, color);
            p.vline(front.right + 1, front.top - 2, front.bottom - 2, color);
        }
    }
}

/// Scroll bar geometry along the axis is `user::scroll_thumb`'s: arrow
/// areas at both ends, the thumb between. Drawn flat in `look`'s
/// colours (the shell's own bars in the palette in use, a program's in
/// [`bars`]): a track, chevrons for the arrows and a slim rounded thumb.
pub fn scroll_bar(
    p: &mut Painter<'_>,
    look: &Palette,
    rect: Rect,
    vertical: bool,
    arrow_size: i32,
    thumb: Option<(i32, i32)>,
    enabled: (bool, bool),
) {
    p.fill(rect, look.scroll_track);
    // (Each arrow by itself: EnableScrollBar disables one or both, #859.)
    let arrow_color = |enabled: bool| if enabled { look.text_dim } else { look.text_disabled };
    let (cx, cy) = (rect.left + rect.width() / 2, rect.top + rect.height() / 2);
    if vertical {
        chevron(p, cx, rect.top + arrow_size / 2, 0, arrow_color(enabled.0));
        chevron(p, cx, rect.bottom - arrow_size / 2 - 1, 1, arrow_color(enabled.1));
    } else {
        chevron(p, rect.left + arrow_size / 2, cy, 2, arrow_color(enabled.0));
        chevron(p, rect.right - arrow_size / 2 - 1, cy, 3, arrow_color(enabled.1));
    }
    if let Some((start, size)) = thumb {
        let bar = if vertical {
            Rect::sized(rect.left + 4, rect.top + start + 1, rect.width() - 8, size - 2)
        } else {
            Rect::sized(rect.left + start + 1, rect.top + 4, size - 2, rect.height() - 8)
        };
        rounded(p, bar, 2, look.scroll_thumb);
    }
}

/// A size box's grip: dots in a triangle in the bottom-right corner (a
/// scroll bar control with SBS_SIZEBOX or SBS_SIZEGRIP, #859).
pub fn size_grip(p: &mut Painter<'_>, rect: Rect, color: Rgb) {
    for row in 0..3 {
        for col in 0..=row {
            let x = rect.right - 3 - col * 4;
            let y = rect.bottom - 3 - (2 - row) * 4;
            p.fill(Rect::sized(x - 1, y - 1, 2, 2), color);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::gfx::{Region, Surface};

    fn painter(surface: &mut Surface) -> Painter<'_> {
        let clip = Region::from_rect(surface.bounds());
        Painter {
            surface,
            clip,
            ox: 0,
            oy: 0,
            mirror: None,
            zoom: Default::default(),
        }
    }

    #[test]
    fn rounded_boxes_cut_their_corners_only() {
        let mut surface = Surface::new(20, 20, 24);
        surface.pixels.fill(0);
        rounded(&mut painter(&mut surface), Rect::new(0, 0, 20, 10), 3, 0xFFFFFF);
        assert_eq!(surface.get(0, 0), Some(0), "corner stays");
        assert_eq!(surface.get(19, 9), Some(0), "corner stays");
        assert_eq!(surface.get(10, 0), Some(0xFFFFFF), "top edge");
        assert_eq!(surface.get(0, 5), Some(0xFFFFFF), "side");
        assert_eq!(surface.get(10, 10), Some(0), "below the box");
        assert_eq!(corner_inset(0, 0), 0);
        assert_eq!(corner_inset(3, 3), 0);
        assert!(corner_inset(3, 0) > corner_inset(3, 2));
    }

    #[test]
    fn caption_buttons_show_state() {
        let rect = Rect::new(0, 0, 26, 17);
        let mut surface = Surface::new(26, 17, 24);
        caption_button(&mut painter(&mut surface), rect, GLYPH_CLOSE, true, false);
        assert_eq!(surface.get(1, 1), Some(caption_active()));
        assert_eq!(surface.get(13, 8), Some(caption_text_active()), "the cross");
        caption_button(&mut painter(&mut surface), rect, GLYPH_CLOSE, true, true);
        assert_eq!(surface.get(1, 1), Some(close_pressed()));
        caption_button(&mut painter(&mut surface), rect, GLYPH_MINIMIZE, false, false);
        assert_eq!(surface.get(1, 1), Some(caption_inactive()));
        assert_eq!(surface.get(13, 8), Some(caption_text_inactive()), "the bar");
        caption_button(&mut painter(&mut surface), rect, GLYPH_MAXIMIZE, true, true);
        assert_eq!(surface.get(1, 1), Some(button_pressed()));
    }

    #[test]
    fn scroll_bars_are_a_track_with_a_thumb_in_the_palette_given() {
        // (#2252: a program's bars in the light palette while the shell
        // is dark, a window that asked for dark ones in the dark.)
        assert_eq!(mode(), Mode::Dark);
        assert_eq!((bars(false), bars(true)), (&LIGHT, &DARK));
        for look in [&LIGHT, &DARK] {
            let mut surface = Surface::new(17, 100, 24);
            scroll_bar(&mut painter(&mut surface), look, Rect::new(0, 0, 17, 100), true, 17, Some((30, 20)), (true, true));
            assert_eq!(surface.get(1, 50), Some(look.scroll_track));
            assert_eq!(surface.get(8, 40), Some(look.scroll_thumb));
            assert_eq!(surface.get(8, 7), Some(look.text_dim), "the up chevron");
        }
        let mut surface = Surface::new(17, 100, 24);
        scroll_bar(&mut painter(&mut surface), palette(), Rect::new(0, 0, 17, 100), true, 17, Some((30, 20)), (true, true));
        assert_eq!(surface.get(1, 50), Some(scroll_track()));
        assert_eq!(surface.get(8, 40), Some(scroll_thumb()));
        assert_eq!(surface.get(8, 70), Some(scroll_track()));
        assert_eq!(surface.get(8, 7), Some(text_dim()), "the up chevron");
        // #859: an arrow EnableScrollBar disabled is drawn greyed, the
        // other as it was.
        scroll_bar(&mut painter(&mut surface), palette(), Rect::new(0, 0, 17, 100), true, 17, Some((30, 20)), (false, true));
        assert_eq!(surface.get(8, 7), Some(text_disabled()), "the up chevron, disabled");
        let down = (0..17).flat_map(|x| (83..100).map(move |y| (x, y))).filter(|&(x, y)| surface.get(x, y) == Some(text_dim())).count();
        assert!(down > 0, "the down chevron stays");
    }

    /// WCAG contrast ratio of two colours.
    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let luminance = |rgb: Rgb| {
            let channel = |shift: u32| {
                let c = ((rgb >> shift) & 0xFF) as f64 / 255.0;
                if c <= 0.03928 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        };
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn system_colours_follow_the_theme_and_stay_readable() {
        use crate::win32::gdi::sys_color;
        assert_eq!(sys_color(2), caption_active());
        assert_eq!(sys_color(3), caption_inactive());
        // (The menu colours are Windows' own, light: menu2654, #2654. OTW's
        // own menus have the look's.)
        assert_eq!((sys_color(4), sys_color(7)), (0xF0F0F0, 0x000000));
        assert_eq!(own_menu(), (surface(), text()));
        // (COLOR_SCROLLBAR is Windows' own, light as a program's bars
        // are: scroll2252, run 51857731710.)
        assert_eq!(sys_color(0), 0xC8C8C8);
        // Programs draw black on window and button faces: they stay light.
        assert_eq!(sys_color(5), 0xFFFFFF);
        assert!(contrast(sys_color(15), 0x000000) > 15.0);
        // Text and its background, as pairs.
        for (background, text) in [
            (5, 8),   // window
            (15, 18), // buttons
            (4, 7),   // menus
            (15, 7),  // Qt 5's menus: COLOR_MENUTEXT on a button face
            (30, 7),  // menu bars
            (29, 14), // a highlighted item
            (2, 9),   // active caption
            (3, 19),  // inactive caption
            (13, 14), // selection
            (24, 23), // tooltips
            (15, 17), // grey text on a button face
        ] {
            let ratio = contrast(sys_color(background), sys_color(text));
            assert!(ratio >= 4.0, "colours {background}/{text}: {ratio:.2}");
        }
        // Menus' disabled items and dim text on the dark panels.
        assert!(contrast(surface(), text_dim()) >= 4.5);
        assert!(contrast(surface(), text_disabled()) >= 2.0);
        assert!(contrast(taskbar(), text()) >= 15.0);
        assert!(contrast(selection(), text()) >= 4.5);
        assert!(contrast(accent_strong(), 0xFFFFFF) >= 4.5);
    }

    /// #552: every text colour on every surface it is drawn on passes
    /// WCAG AA, in both looks; the parts of controls (the focus ring, a
    /// scroll bar's thumb) 3:1.
    #[test]
    fn both_palettes_pass_wcag_aa() {
        for palette in [&DARK, &LIGHT, &HIGH_CONTRAST] {
            // High contrast (#553): AAA, 7:1.
            let least = if palette == &HIGH_CONTRAST { 7.0 } else { 4.5 };
            for (name, fg, bg) in palette.text_pairs() {
                let ratio = contrast(fg, bg);
                assert!(ratio >= least, "{:?}: {name} {fg:06x} on {bg:06x}: {ratio:.2}", palette.mode);
            }
            for bg in [palette.surface, palette.raised, palette.accent_strong] {
                // (High contrast's yellow ring and cyan "on" fill cannot
                // both stand apart from black and from each other; the
                // panels' ring is drawn a pixel outside its item, on the
                // black around it.)
                if palette == &HIGH_CONTRAST && bg == palette.accent_strong {
                    continue;
                }
                assert!(contrast(palette.ring, bg) >= 3.0, "{:?}: the ring on {bg:06x}", palette.mode);
            }
            assert!(contrast(palette.faint, palette.surface) >= 3.0, "{:?}: faint", palette.mode);
            assert!(contrast(palette.text_disabled, palette.surface) >= 2.0, "{:?}: disabled", palette.mode);
            assert!(contrast(palette.scroll_thumb, palette.scroll_track) >= 2.0, "{:?}: the thumb", palette.mode);
        }
        assert!(DARK.text_pairs().len() >= 30);
        // Light is light, dark is dark.
        assert!(contrast(LIGHT.surface, 0xFFFFFF) < 1.2 && contrast(DARK.surface, 0x000000) < 1.5);
    }

    /// #552: the look chosen is what everything draws with, the system
    /// colours too, and it is kept as Windows keeps it.
    #[test]
    fn the_chosen_palette_is_the_one_in_use() {
        use crate::win32::gdi::sys_color;
        assert_eq!(mode(), Mode::Dark, "dark before any choice");
        assert_eq!(text(), DARK.text);
        assert!(set_mode(Mode::Light));
        assert!(!set_mode(Mode::Light), "no change");
        assert_eq!((text(), surface(), accent()), (LIGHT.text, LIGHT.surface, LIGHT.accent));
        assert_eq!(own_menu(), (LIGHT.surface, LIGHT.text));
        assert_eq!((sys_color(4), sys_color(7)), (0xF0F0F0, 0x000000), "COLOR_MENU, COLOR_MENUTEXT");
        assert_eq!(sys_color(2), LIGHT.caption_active);
        assert_eq!(desktop_shade(700, 700), LIGHT.desktop);
        // A caption drawn now is light.
        let mut s = Surface::new(26, 17, 24);
        caption_button(&mut painter(&mut s), Rect::new(0, 0, 26, 17), GLYPH_MINIMIZE, true, false);
        assert_eq!(s.get(1, 1), Some(LIGHT.caption_active));
        // The close button pressed keeps a white cross on red.
        caption_button(&mut painter(&mut s), Rect::new(0, 0, 26, 17), GLYPH_CLOSE, true, true);
        assert_eq!(s.get(13, 8), Some(0xFFFFFF));
        assert!(set_mode(Mode::Dark));
        assert_eq!(own_menu(), (DARK.surface, DARK.text));
        assert_eq!((sys_color(4), sys_color(7)), (0xF0F0F0, 0x000000), "the same in the dark look (#2654)");
    }

    #[test]
    fn the_choice_is_kept_in_the_registry_and_told_to_programs() {
        use crate::win32::registry;
        let hkcu = "HKEY_USERS\\S-1-5-21-552-552-552-1001";
        let key = alloc::format!("{hkcu}\\{PERSONALIZE}");
        assert_eq!(saved(hkcu), Mode::Dark, "nothing kept: dark");
        let before = test_broadcasts();
        assert!(apply(hkcu, Mode::Light));
        assert_eq!(mode(), Mode::Light);
        assert_eq!(registry::query(&key, "AppsUseLightTheme"), Some((REG_DWORD, 1u32.to_le_bytes().to_vec())));
        assert_eq!(registry::query(&key, "SystemUsesLightTheme"), Some((REG_DWORD, 1u32.to_le_bytes().to_vec())));
        assert_eq!(saved(hkcu), Mode::Light);
        assert_eq!(test_broadcasts(), before + 1, "programs told");
        // The same again: kept, nobody told.
        assert!(!apply(hkcu, Mode::Light));
        assert_eq!(test_broadcasts(), before + 1);
        assert!(apply(hkcu, Mode::Dark));
        assert_eq!(registry::query(&key, "AppsUseLightTheme"), Some((REG_DWORD, 0u32.to_le_bytes().to_vec())));
        assert_eq!(saved(hkcu), Mode::Dark);
        assert_eq!(test_broadcasts(), before + 2);
    }

    /// What Windows does (scripts/windows-oracle/theme552.c, Server 2022,
    /// run 50509463777): both values are REG_DWORD, 1 for light; writing
    /// either is followed at once by WM_SETTINGCHANGE "ImmersiveColorSet"
    /// (wParam 0) to every top-level window, a Unicode one and an ANSI
    /// one alike: what `save` writes and `change_messages` sends.
    #[test]
    fn the_values_and_the_message_are_windows() {
        let windows = include_str!("testdata/theme552-windows.txt");
        for name in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
            assert!(windows.lines().any(|l| l.starts_with(&alloc::format!("value {name} type={REG_DWORD} size=4 "))), "{name}");
        }
        let changes: Vec<&str> = windows.lines().filter(|l| l.contains("WM_SETTINGCHANGE")).collect();
        assert!(changes.iter().any(|l| l.contains("[write AppsUseLightTheme] W ")), "a write alone tells the programs");
        assert!(changes.iter().any(|l| l.contains("[write AppsUseLightTheme] A ")));
        for line in &changes {
            assert!(line.ends_with(&alloc::format!("WM_SETTINGCHANGE wp=0 lp=\"{IMMERSIVE_COLOR_SET}\"")), "{line}");
        }
        let (_, m) = &change_messages(&[(1, 2)])[0];
        assert_eq!((m.message, m.wparam), (WM_SETTINGCHANGE, 0));
    }

    /// What a program's windows get: WM_SETTINGCHANGE, wParam 0, lParam
    /// the Unicode text "ImmersiveColorSet", without being waited for;
    /// each window its own message (and its own copy of the text).
    #[test]
    fn programs_are_told_with_immersive_color_set() {
        use crate::win32::xmsg;
        let all = change_messages(&[(0x1_0010, 7), (0x1_0020, 7), (0x2_0010, 9)]);
        assert_eq!(all.len(), 6, "two messages for each window");
        let messages: Vec<_> = all.iter().filter(|(_, m)| m.message == WM_SETTINGCHANGE).cloned().collect();
        assert_eq!(messages.len(), 3);
        for ((pid, m), (hwnd, want_pid)) in messages.iter().zip([(0x1_0010, 7), (0x1_0020, 7), (0x2_0010, 9)]) {
            assert_eq!((*pid, m.hwnd, m.message, m.wparam), (want_pid, hwnd, 0x001A, 0));
            assert!(m.wide && m.kind == xmsg::Kind::Notify && m.lparam != 0);
            let text: Vec<u16> = m.data.as_ref().unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            assert_eq!(String::from_utf16_lossy(&text), "ImmersiveColorSet\0");
        }
        assert!(is_change(&messages[0].1));
        let mut other = messages[0].1.clone();
        other.from = 4;
        assert!(!is_change(&other), "a program's own broadcast");
        other.from = 0;
        other.data = Some(b"P\0o\0l\0i\0c\0y\0\0\0".to_vec());
        assert!(!is_change(&other));
        // Frames are drawn again.
        let mut gui = crate::win32::GuiState::default();
        gui.windows.push(crate::win32::GuestWindow { hwnd: 1, ..Default::default() });
        gui.windows.push(crate::win32::GuestWindow { hwnd: 2, ..Default::default() });
        frames_follow(&mut gui);
        assert!(gui.windows.iter().all(|w| w.nc_dirty));
        // Laid out in the receiver as it is: lParam points at the text.
        let data = messages[0].1.data.clone().unwrap();
        assert_eq!(xmsg::unmarshal(0x001A, &data, 0x5000, false), (data.clone(), 0x5000));
    }

    /// After each WM_SETTINGCHANGE "ImmersiveColorSet" a window gets
    /// WM_DWMCOLORIZATIONCOLORCHANGED: wParam the colorization colour
    /// DwmGetColorizationColor answers, lParam its opaque-blend flag (1),
    /// as Windows Server 2022 sends it (theme552.c, theme488.c).
    #[test]
    fn the_colorization_colour_follows_the_settings_change() {
        let windows = include_str!("testdata/theme488-windows.txt");
        let dwm = windows.lines().find(|l| l.starts_with("DwmGetColorizationColor ")).unwrap();
        assert!(dwm.ends_with(" opaque=1"), "{dwm}");
        let colour = dwm.split_whitespace().find_map(|w| w.strip_prefix("color=0x")).unwrap();
        let colour = u32::from_str_radix(colour, 16).unwrap();
        // Each change: the setting, then the colour (sent again and
        // again, in that order).
        let told: Vec<&str> = windows.lines().filter(|l| l.contains("[dwm write AppsUseLightTheme]")).collect();
        assert!(told[0].contains("WM_SETTINGCHANGE") && told[1].contains("message 0x320"), "{told:?}");
        for line in told.iter().filter(|l| l.contains("message 0x320")) {
            assert!(line.ends_with(&alloc::format!("wp={colour:#x} lp=0x1")), "{line}");
        }
        for line in include_str!("testdata/theme552-windows.txt").lines().filter(|l| l.contains("message 0x320")) {
            assert!(line.ends_with(&alloc::format!("wp={colour:#x} lp=0x1")), "{line}");
        }
        // The colour of the user's accent (the DWM key's ColorizationColor
        // and AccentColor name it), on both Windows versions.
        for windows in [windows, include_str!("testdata/theme488-windows2025.txt")] {
            let value = |name: &str| {
                let line = windows.lines().find(|l| l.starts_with(&alloc::format!("value {name} type=4 "))).unwrap();
                u32::from_str_radix(line.rsplit("dword=0x").next().unwrap(), 16).unwrap()
            };
            let dwm = windows.lines().find(|l| l.starts_with("DwmGetColorizationColor ")).unwrap();
            let colour = u32::from_str_radix(dwm.split_whitespace().find_map(|w| w.strip_prefix("color=0x")).unwrap(), 16).unwrap();
            let accent = value("ColorizationColor") & 0xFF_FFFF;
            // (AccentColor is the same accent as a COLORREF.)
            assert_eq!(gfx_colorref(value("AccentColor") & 0xFF_FFFF), accent);
            assert_eq!(colorization_of(accent), colour, "{accent:06x}");
        }
        // OTW's: the accent in use, in both looks.
        for mode in [Mode::Dark, Mode::Light] {
            set_mode(mode);
            let all = change_messages(&[(0x1_0010, 7)]);
            let (pid, m) = &all[1];
            assert_eq!((*pid, m.hwnd, m.message, m.wparam, m.lparam), (7, 0x1_0010, WM_DWMCOLORIZATIONCOLORCHANGED, colorization_of(accent()), 1));
            assert!(m.data.is_none() && m.kind == crate::win32::xmsg::Kind::Notify && m.from == 0);
            assert_eq!(m.wparam >> 24, 0xE3);
            assert!(!is_change(m), "frames follow the settings change, once");
        }
        set_mode(Mode::Dark);
    }

    /// A COLORREF (0x00BBGGRR) as 0xRRGGBB.
    fn gfx_colorref(value: u32) -> u32 {
        (value & 0xFF) << 16 | (value & 0xFF00) | (value >> 16 & 0xFF)
    }

    #[test]
    fn the_desktop_darkens_towards_the_taskbar() {
        assert_eq!(desktop_shade(700, 700), desktop());
        let (top, bottom) = (desktop_shade(0, 700), desktop_shade(699, 700));
        assert!(top & 0xFF > bottom & 0xFF);
        assert_eq!(desktop_shade(-5, 700), desktop_shade(0, 700));
    }

    #[test]
    fn active_and_inactive_frames_differ() {
        assert_ne!(frame_outline(true), frame_outline(false));
        assert_ne!(caption(true), caption(false));
        assert_ne!(caption_text(true), caption_text(false));
    }
}
