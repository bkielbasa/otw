//! Per-process theme state, manifest inspection, dark-mode queries,
//! caption options, and themed field border/fill colours (#2821).
//!
//! Kept in the Win32 core so `SharedState`, `sxs`, `module`, `native_dlls`,
//! and `user` never name the `uxtheme` DLL implementation; re-exported
//! from `win32::theme` and `win32::uxtheme`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};

use crate::win32::gfx::Rgb;
use crate::win32::{ApiContext, SharedState};

/// STAP_ALLOW_NONCLIENT | STAP_ALLOW_CONTROLS | STAP_ALLOW_WEBCONTENT.
pub const STAP_ALL: u32 = 7;
pub const STAP_ALLOW_CONTROLS: u32 = 2;
/// STAP_ALLOW_NONCLIENT | STAP_ALLOW_CONTROLS: what GetThemeAppProperties
/// says until SetThemeAppProperties, with comctl32 6 or without
/// (theme1080, theme1082).
pub const STAP_NONCLIENT_CONTROLS: u32 = 3;

/// `SetPreferredAppMode`'s modes.
pub const APP_MODE_ALLOW_DARK: u32 = 1;
pub const APP_MODE_FORCE_DARK: u32 = 2;
pub const APP_MODE_FORCE_LIGHT: u32 = 3;

/// `SetWindowThemeAttribute`'s WTNCA_* bits.
pub const NODRAWCAPTION: u32 = 1;
pub const NODRAWICON: u32 = 2;

/// A disabled control's face: the button face colour.
pub const FACE_DISABLED: Rgb = 0xF0F0F0;
/// Outlines of buttons and fields; hovered fields; disabled outlines.
pub const LINE: Rgb = 0xADADB5;
pub const LINE_HOT: Rgb = 0x7E7E88;
pub const LINE_DISABLED: Rgb = 0xD0D0D5;
/// Fields: edit boxes, check boxes.
pub const FIELD: Rgb = 0xFFFFFF;
/// Ink on the light faces.
pub const INK: Rgb = 0x000000;
pub const INK_DISABLED: Rgb = 0x6D6D6D;

/// A field (edit box, combo box border) in state normal, hot, focused,
/// disabled, read-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Normal,
    Hot,
    Focused,
    Disabled,
    ReadOnly,
}

/// Fill, border, and text colours for a [`Field`] in `state`.
pub fn field_colours(state: Field) -> (Rgb, Rgb, Rgb) {
    match state {
        Field::Normal => (FIELD, LINE, INK),
        Field::Hot => (FIELD, LINE_HOT, INK),
        Field::Focused => (FIELD, super::theme::accent(), INK),
        Field::Disabled => (FACE_DISABLED, LINE_DISABLED, INK_DISABLED),
        Field::ReadOnly => (FACE_DISABLED, LINE, INK),
    }
}

/// A process's theme state.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The program uses comctl32 6 (its manifest, or an activation
    /// context it made): it is themed, OTW's controls draw through the
    /// theme.
    pub themed: bool,
    /// `SetThemeAppProperties`'s flags, `None` until set (all allowed).
    pub app_properties: Option<u32>,
    /// The theme is loaded in the process: what `IsAppThemed` says
    /// (theme1082, #1082).
    pub loaded: bool,
    /// The theme each window last opened (`GetWindowTheme`).
    pub window_themes: BTreeMap<u32, u32>,
    /// Windows themed off with `SetWindowTheme(hwnd, L"", L"")`.
    pub unthemed_windows: BTreeSet<u32>,
    /// `SetPreferredAppMode`'s mode (ordinal 135): 0 default, 1 allow
    /// dark, 2 force dark, 3 force light; any other value is kept as given.
    pub app_mode: u32,
    /// Windows `AllowDarkModeForWindow` (ordinal 133) allowed dark mode.
    pub dark_windows: BTreeSet<u32>,
    /// What `SetWindowTheme` gave each window: its sub-application name
    /// and sub-id list (None: NULL).
    pub window_names: BTreeMap<u32, (Option<String>, Option<String>)>,
    /// `SetWindowThemeAttribute`'s WTNCA_* bits of each window.
    pub caption_options: BTreeMap<u32, u32>,
}

impl State {
    /// `GetThemeAppProperties`: what `SetThemeAppProperties` set, else
    /// the non-client area and controls, with comctl32 6 or without.
    pub fn app_properties(&self) -> u32 {
        self.app_properties.unwrap_or(STAP_NONCLIENT_CONTROLS)
    }

    /// Whether window `hwnd` draws themed: the program is, and the window
    /// was not themed off (`SetWindowTheme(hwnd, L"", L"")`).
    pub fn window_themed(&self, hwnd: u32) -> bool {
        self.themed && !self.unthemed_windows.contains(&hwnd) && !crate::win32::access::high_contrast()
    }

    /// The class list a window's `OpenThemeData(hwnd, list)` opens: the
    /// window's sub-id list (`SetWindowTheme`) stands for `list`.
    pub fn class_list(&self, hwnd: u32, list: &str) -> String {
        match self.window_names.get(&hwnd) {
            Some((_, Some(ids))) if !ids.is_empty() => ids.clone(),
            _ => list.into(),
        }
    }
}

/// Whether a manifest makes the program use comctl32 6: it depends on
/// Microsoft.Windows.Common-Controls, version 6 or later.
pub fn manifest_uses_common_controls_6(manifest: &str) -> bool {
    let lower = manifest.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("microsoft.windows.common-controls").map(|found| from + found) {
        from = at + 1;
        let start = lower[..at].rfind('<').unwrap_or(0);
        let end = lower[at..].find('>').map_or(lower.len(), |e| at + e);
        let tag = &lower[start..end];
        let Some(version) = tag.find("version").map(|v| &tag[v + "version".len()..]) else { continue };
        let digits: String = version
            .trim_start_matches(|c: char| c == '=' || c == '"' || c == '\'' || c.is_whitespace())
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if digits.parse::<u32>().is_ok_and(|major| major >= 6) {
            return true;
        }
    }
    false
}

/// Whether the process is themed.
pub fn themed(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().uxtheme.themed
}

/// The theme is loaded in the process ([`State::loaded`]): IsThemeActive,
/// IsCompositionActive, OpenThemeData and DwmIsCompositionEnabled load it.
pub fn load(ctx: &ApiContext) {
    ctx.shared.borrow_mut().uxtheme.loaded = true;
}

/// The process made a window: the theme is loaded with it, unless
/// SetThemeAppProperties(0) came first (theme1082's props0).
pub fn window_made(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    if shared.uxtheme.app_properties != Some(0) {
        shared.uxtheme.loaded = true;
    }
}

/// Whether window `hwnd`, one of OTW's own controls, draws through the
/// theme's parts (#488).
pub fn draws_themed(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().uxtheme.window_themed(hwnd)
}

/// Whether the user's `value` (`AppsUseLightTheme` or
/// `SystemUsesLightTheme`) asks for dark: it is 0. Not there, OTW's look
/// in use decides.
pub fn user_wants_dark_in(shared: &SharedState, value: &str) -> bool {
    let hkcu = shared.token.hkcu().join("\\");
    let key = alloc::format!("{hkcu}\\{}", super::theme::PERSONALIZE);
    match crate::win32::registry::query(&key, value) {
        Some((_, data)) if data.len() >= 4 => data[..4] == [0, 0, 0, 0],
        _ => super::theme::mode() == super::theme::Mode::Dark,
    }
}

/// ShouldAppsUseDarkMode as Windows answers it (theme488.c).
pub fn should_apps_use_dark_mode(app_mode: u32, apps_dark: bool) -> bool {
    match app_mode {
        APP_MODE_FORCE_DARK => true,
        APP_MODE_FORCE_LIGHT => false,
        _ => apps_dark,
    }
}

/// IsDarkModeAllowedForApp: the program allowed or forced dark mode.
pub fn dark_mode_allowed_for_app(app_mode: u32) -> bool {
    matches!(app_mode, APP_MODE_ALLOW_DARK | APP_MODE_FORCE_DARK)
}

/// Whether sub-application `app` has a dark `SCROLLBAR` class in Windows'
/// visual style (`DarkMode_Explorer`, `DarkMode_DarkTheme`; #2252).
pub fn dark_scrollbar_subapp(app: &str) -> bool {
    let app = app.trim();
    app.eq_ignore_ascii_case("DarkMode_Explorer") || app.eq_ignore_ascii_case("DarkMode_DarkTheme")
}

/// Whether window `hwnd`'s caption shows its title, and its icon.
pub fn caption_shows(shared: &SharedState, hwnd: u32) -> (bool, bool) {
    let options = shared.uxtheme.caption_options.get(&hwnd).copied().unwrap_or(0);
    (options & NODRAWCAPTION == 0, options & NODRAWICON == 0)
}
