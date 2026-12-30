//! UxTheme.dll: one built-in visual style, OTW's own look, drawn by OTW
//! (no .msstyles file). Programs that use comctl32 6 (a manifest naming
//! Microsoft.Windows.Common-Controls 6, or an activation context made
//! from one, as Windows Forms' `Application.EnableVisualStyles` makes)
//! draw OTW's controls through the theme, and `OpenThemeData` gives
//! handles for the classes Windows' style has, whose parts are there, measure and
//! take fonts as Windows' ([`parts`], measured) and draw and colour
//! themselves as [`look`] says (OTW's look). Every other program opens
//! the same theme data (theme1080, #1080), but OTW's controls draw
//! classic for it. `IsAppThemed` follows neither: it says whether the
//! theme is loaded in the process ([`State::loaded`], theme1082, #1082).
//!
//! A theme handle is a class: [`HANDLE_BASE`] plus the class's index.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod animation;
pub mod buffered;
pub mod draw;
pub mod hints;
pub mod look;
pub mod metrics;
pub mod options;
pub mod parts;
pub mod subapps;
pub mod texture;

use std::collections::{BTreeMap, BTreeSet};

use self::look::{Class, Look};
use crate::{
    kernel::pe::ImportName,
    win32::{gdi, gfx::{self, Rect}, unicode, user::Painter, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

const S_OK: u32 = 0;
const E_INVALIDARG: u32 = 0x8007_0057;
const E_FAIL: u32 = 0x8000_4005;
/// DTTOPTS's dwFlags.
const DTT_TEXTCOLOR: u32 = 0x1;
const DTT_BORDERCOLOR: u32 = 0x2;
const DTT_BORDERSIZE: u32 = 0x20;
const DTT_COLORPROP: u32 = 0x80;
const DTT_CALCRECT: u32 = 0x200;
const E_POINTER: u32 = 0x8000_4003;
const E_HANDLE: u32 = 0x8007_0006;
/// HRESULT_FROM_WIN32(ERROR_NOT_FOUND): no such property.
const E_PROP_ID_UNSUPPORTED: u32 = 0x8007_0490;
/// HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER).
const E_INSUFFICIENT_BUFFER: u32 = 0x8007_007A;

/// The first theme handle.
pub const HANDLE_BASE: u32 = 0x7A70_0100;

/// STAP_ALLOW_NONCLIENT | STAP_ALLOW_CONTROLS | STAP_ALLOW_WEBCONTENT.
const STAP_ALL: u32 = 7;
const STAP_ALLOW_CONTROLS: u32 = 2;
/// STAP_ALLOW_NONCLIENT | STAP_ALLOW_CONTROLS: what GetThemeAppProperties
/// says until SetThemeAppProperties, with comctl32 6 or without
/// (theme1080, theme1082).
const STAP_NONCLIENT_CONTROLS: u32 = 3;

/// The name Windows 10 gives its theme, so that programs keyed to known
/// themes (WPF picks its Aero2 styles by it) take their Windows 10 path.
pub const THEME_FILE: &str = "C:\\Windows\\Resources\\Themes\\Aero\\Aero.msstyles";
/// What `GetThemeDocumentationProperty` says the theme is.
pub const DISPLAY_NAME: &str = "OTW";

/// A process's theme state.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The program uses comctl32 6 (its manifest, or an activation
    /// context it made): it is themed, OTW's controls draw through the
    /// theme. The visual style is on for every program either way: one
    /// without comctl32 6 still has IsThemeActive and opens theme data
    /// (theme1080, #1080).
    pub themed: bool,
    /// `SetThemeAppProperties`'s flags, `None` until set (all allowed).
    pub app_properties: Option<u32>,
    /// The theme is loaded in the process: what `IsAppThemed` says
    /// (theme1082, #1082; the same with comctl32 6 or without, console or
    /// GUI program, Server 2022 and 2025). Not at the start; from the
    /// first window the process makes (any: hidden, message-only, a
    /// control, on any thread; already in its WM_NCCREATE) unless
    /// `SetThemeAppProperties(0)` came first, and from the first
    /// `IsThemeActive`, `IsCompositionActive`, `OpenThemeData` or
    /// `DwmIsCompositionEnabled`. Not
    /// from PeekMessage, GetDC, RegisterClass, LoadLibrary(comctl32),
    /// `GetThemeAppProperties`, `SetThemeAppProperties` or time; it stays
    /// once loaded (the window destroyed, `SetThemeAppProperties(0)`).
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
    /// and sub-id list (None: NULL). A sub-id list stands for the class
    /// list the window's control opens its theme with.
    pub window_names: BTreeMap<u32, (Option<String>, Option<String>)>,
    /// `SetWindowThemeAttribute`'s WTNCA_* bits of each window ([`options`]).
    pub caption_options: BTreeMap<u32, u32>,
    /// The buffered paints under way (`BeginBufferedPaint`, #488).
    pub buffered: BTreeMap<u32, buffered::Buffer>,
    /// `EnableThemeDialogTexture`'s flags of each window ([`texture`]).
    pub dialog_textures: BTreeMap<u32, texture::Texture>,
    /// The texture brushes made, by colour ([`texture`]).
    pub texture_brushes: Vec<(u32, u32)>,
    /// The theme-changed notices sent (hwnd, message, wParam, lParam), for
    /// the unit tests.
    #[cfg(test)]
    pub sent: Vec<(u32, u32, u32, u32)>,
}

impl State {
    /// `GetThemeAppProperties`: what `SetThemeAppProperties` set, else
    /// the non-client area and controls, with comctl32 6 or without
    /// (Windows answers 3 both ways: theme1080, theme1082).
    pub fn app_properties(&self) -> u32 {
        self.app_properties.unwrap_or(STAP_NONCLIENT_CONTROLS)
    }

    /// Whether window `hwnd` draws themed: the program is, and the window
    /// was not themed off (`SetWindowTheme(hwnd, L"", L"")`), as
    /// comctl32 6's `GetWindowTheme` check.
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

/// WM_THEMECHANGED, and what `SetWindowTheme` sends with it: wParam -1
/// and lParam 0x80000001 (measured, scripts/windows-oracle/theme488b.c).
pub const WM_THEMECHANGED: u32 = 0x031A;
pub const SET_WINDOW_THEME_WPARAM: u32 = u32::MAX;
pub const SET_WINDOW_THEME_LPARAM: u32 = 0x8000_0001;

/// SetWindowTheme(hwnd, sub-application, sub-id list) as Windows does it
/// (#1046, measured on Server 2022 and 2025): no window (NULL, destroyed)
/// fails with E_HANDLE; an empty sub-id list (whatever the sub-application)
/// turns the window's theme off, anything else on, and both names replace
/// what the window had. The window's open theme is dropped
/// (GetWindowTheme answers NULL until its control opens one again), and
/// the window, not its children, is sent WM_THEMECHANGED (wParam -1,
/// lParam 0x80000001) at once; a top-level window that stays themed also
/// has its frame calculated again (SWP_FRAMECHANGED: WM_WINDOWPOSCHANGING,
/// WM_NCCALCSIZE, WM_WINDOWPOSCHANGED). The desktop takes it and gets
/// nothing.
pub fn set_window_theme(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, app: Option<String>, ids: Option<String>) -> u32 {
    let desktop = hwnd == crate::win32::user::DESKTOP_HWND;
    if hwnd == 0 || !(desktop || crate::win32::user::is_window(ctx, hwnd) || crate::win32::xmsg::other_process(ctx, hwnd).is_some()) {
        return E_HANDLE;
    }
    let off = ids.as_deref() == Some("");
    {
        let state = &mut ctx.shared.borrow_mut().uxtheme;
        if off {
            state.unthemed_windows.insert(hwnd);
        } else {
            state.unthemed_windows.remove(&hwnd);
        }
        state.window_themes.remove(&hwnd);
        state.window_names.insert(hwnd, (app, ids));
    }
    if desktop {
        return S_OK;
    }
    // (Its own scroll bars are drawn again: dark or light by its name, #2252.)
    let top_level = ctx.shared.borrow_mut().gui.window_mut(hwnd).is_some_and(|w| {
        w.nc_dirty |= w.style & (crate::win32::user::WS_HSCROLL | crate::win32::user::WS_VSCROLL) != 0;
        w.style & crate::win32::user::WS_CHILD == 0
    });
    #[cfg(test)]
    ctx.shared.borrow_mut().uxtheme.sent.push((hwnd, WM_THEMECHANGED, SET_WINDOW_THEME_WPARAM, SET_WINDOW_THEME_LPARAM));
    crate::win32::user::send(ctx, memory, hwnd, WM_THEMECHANGED, SET_WINDOW_THEME_WPARAM, SET_WINDOW_THEME_LPARAM);
    if top_level && !off {
        // SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED.
        crate::win32::user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, 0x37);
    }
    S_OK
}

/// The handle of a class.
pub fn handle(class: Class) -> u32 {
    HANDLE_BASE + class.index()
}

/// The first handle of the sub-application classes (#1047).
const VARIANT_BASE: u32 = HANDLE_BASE + 0x400;

/// What a theme handle opened: a class of the style, or one of its
/// sub-application variants (`Explorer::TREEVIEW`, [`subapps`]), with
/// parts and colours of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub class: Class,
    /// The index into [`subapps::VARIANTS`].
    pub variant: Option<u16>,
}

impl From<Class> for Theme {
    fn from(class: Class) -> Self {
        Theme { class, variant: None }
    }
}

impl Theme {
    /// The name Windows' measurements have it under (`BUTTON`,
    /// `DarkMode_Explorer::BUTTON`).
    pub fn name(self) -> &'static str {
        self.variant.map_or(self.class.name(), |v| subapps::VARIANTS[usize::from(v)])
    }

    pub fn handle(self) -> u32 {
        self.variant.map_or(handle(self.class), |v| VARIANT_BASE + u32::from(v))
    }

    /// The variant `app::class` Windows' style has (application names in
    /// any case).
    pub fn variant(app: &str, class: Class) -> Option<Theme> {
        let name = subapps::VARIANTS.iter().position(|v| v.split_once("::").is_some_and(|(a, c)| a.eq_ignore_ascii_case(app.trim()) && c == class.name()))?;
        Some(Theme { class, variant: Some(name as u16) })
    }

    /// Whether the part is drawn in OTW's dark look: a dark-mode
    /// application's part Windows draws dark, or with light text.
    pub fn dark(self, part: i32, state: i32) -> bool {
        // (A dark-mode scroll bar whole, its hot and pressed parts too:
        // the base class's are light, #2252.)
        if self.class == Class::ScrollBar && self.variant.is_some() && self.name().starts_with("DarkMode") {
            return true;
        }
        // (A dark-mode menu's popup parts whole, its separators, arrows
        // and check marks with the ground they are on; its bar's parts
        // are light on Windows, theme488b. No other variant is dark,
        // #2654.)
        if self.class == Class::Menu {
            return part >= 9 && self.variant.is_some() && self.name().starts_with("DarkMode");
        }
        self.variant.is_some()
            && parts::find(self.name(), part, state).is_some_and(|row| row.dark || (row.ink == parts::Ink::OnDark && self.name().starts_with("DarkMode")))
    }

    /// A dark-mode Button's BP_CHECKBOX: on Server 2025 its text is light,
    /// dimmed in the disabled states; on 2022, which [`parts`] has, it has
    /// a colour in the disabled states only (label2713.c, #2713).
    fn check_box_in_dark_mode(self, part: i32) -> bool {
        self.class == Class::Button && part == 3 && self.variant.is_some() && self.name().starts_with("DarkMode")
    }

    /// Whether GetThemeColor has a text colour for the part (label2713.c,
    /// #2713, #2768): Windows fails with 80070490 where its style has none.
    fn has_text_color(self, part: i32, state: i32) -> bool {
        self.check_box_in_dark_mode(part)
            || parts::find(self.name(), part, state).is_some_and(|row| row.ink != parts::Ink::None)
    }
}

/// The class of a handle.
pub fn class_of(handle: u32) -> Option<Class> {
    theme_of(handle).map(|theme| theme.class)
}

/// What a handle opened.
pub fn theme_of(handle: u32) -> Option<Theme> {
    if let Some(variant) = handle.checked_sub(VARIANT_BASE).filter(|&v| (v as usize) < subapps::VARIANTS.len()) {
        let name = subapps::VARIANTS[variant as usize];
        return Some(Theme { class: Class::named(name)?, variant: Some(variant as u16) });
    }
    let index = handle.checked_sub(HANDLE_BASE)?;
    look::CLASSES.get(index as usize).copied().map(Theme::from)
}

/// What OpenThemeData opens for a `;`-separated class list (#1047): the
/// first class the style has, as the sub-application variant the item
/// names (`Explorer::TreeView`) or, failing that, the one of the
/// window's sub-application (SetWindowTheme), where Windows' style has
/// that variant; else the base class. `dark` ([`dark_themes`]): the dark
/// one goes before each of them where the style has it, `DarkMode_Explorer`
/// for `Explorer` and `DarkMode` for no sub-application (#2713).
pub fn theme_in_list(list: &str, app: Option<&str>, dark: bool) -> Option<Theme> {
    list.split(';').find_map(|item| {
        let class = Class::named(item)?;
        let app = item.trim().split_once("::").map(|(a, _)| a).or(app);
        let own = || app.and_then(|app| Theme::variant(app, class));
        let dark = dark.then(|| Theme::variant(&app.map_or("DarkMode".into(), |app| format!("DarkMode_{}", app.trim())), class)).flatten();
        Some(dark.or_else(own).unwrap_or(class.into()))
    })
}

/// The first class of a `;`-separated class list the style has.
pub fn class_in_list(list: &str) -> Option<Class> {
    list.split(';').find_map(Class::named)
}

/// Whether a manifest makes the program use comctl32 6: it depends on
/// Microsoft.Windows.Common-Controls, version 6 or later.
pub fn manifest_uses_common_controls_6(manifest: &str) -> bool {
    let lower = manifest.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("microsoft.windows.common-controls").map(|found| from + found) {
        from = at + 1;
        // The assemblyIdentity element around the name.
        let start = lower[..at].rfind('<').unwrap_or(0);
        let end = lower[at..].find('>').map_or(lower.len(), |e| at + e);
        let tag = &lower[start..end];
        let Some(version) = tag.find("version").map(|v| &tag[v + "version".len()..]) else { continue };
        let digits: String = version.trim_start_matches(|c: char| c == '=' || c == '"' || c == '\'' || c.is_whitespace()).chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.parse::<u32>().is_ok_and(|major| major >= 6) {
            return true;
        }
    }
    false
}

/// The dark mode functions uxtheme.dll exports by ordinal only (#1029):
/// what Notepad++, Chromium and other Win32 programs load to follow the
/// system's dark mode. Windows has no names for them (GetProcAddress by
/// name fails), so neither has OTW: these are only the dispatcher's.
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("uxtheme.dll") {
        return None;
    }
    Some(match ordinal {
        104 => "#104 RefreshImmersiveColorPolicyState",
        132 => "#132 ShouldAppsUseDarkMode",
        133 => "#133 AllowDarkModeForWindow",
        135 => "#135 SetPreferredAppMode",
        136 => "#136 FlushMenuThemes",
        137 => "#137 IsDarkModeAllowedForWindow",
        138 => "#138 ShouldSystemUseDarkMode",
        139 => "#139 IsDarkModeAllowedForApp",
        _ => return None,
    })
}

/// The named functions the Windows SDK's uxtheme.lib imports by ordinal
/// (uxord2069, runs 51708923441 on Server 2025 and 2022: its only two
/// ordinal members; uxtheme.dll has these names at these ordinals and
/// GetProcAddress by either gives the same function). Qt 6.11's
/// windowsvista style draws every theme part through #47, so without it
/// OBS Studio's radio buttons had no circles (#2069).
pub fn named_ordinal(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("uxtheme.dll") {
        return None;
    }
    Some(match ordinal {
        47 => "DrawThemeBackgroundEx",
        61 => "OpenThemeDataEx",
        _ => return None,
    })
}

/// The argument count of an [`ordinal_name`] function.
pub fn ordinal_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "#104 RefreshImmersiveColorPolicyState" | "#132 ShouldAppsUseDarkMode" | "#136 FlushMenuThemes"
        | "#138 ShouldSystemUseDarkMode" | "#139 IsDarkModeAllowedForApp" => 0,
        "#135 SetPreferredAppMode" | "#137 IsDarkModeAllowedForWindow" => 1,
        "#133 AllowDarkModeForWindow" => 2,
        _ => return None,
    })
}

/// `SetPreferredAppMode`'s modes.
pub const APP_MODE_ALLOW_DARK: u32 = 1;
pub const APP_MODE_FORCE_DARK: u32 = 2;
pub const APP_MODE_FORCE_LIGHT: u32 = 3;

/// Whether the user's `value` (`AppsUseLightTheme` or
/// `SystemUsesLightTheme`) asks for dark: it is 0. Not there, OTW's look
/// in use decides.
fn user_wants_dark(ctx: &ApiContext, value: &str) -> bool {
    user_wants_dark_in(&ctx.shared.borrow(), value)
}

/// [`user_wants_dark`] for whoever holds the state.
pub fn user_wants_dark_in(shared: &crate::win32::SharedState, value: &str) -> bool {
    let hkcu = shared.token.hkcu().join("\\");
    let key = alloc::format!("{hkcu}\\{}", crate::win32::theme::PERSONALIZE);
    match crate::win32::registry::query(&key, value) {
        Some((_, data)) if data.len() >= 4 => data[..4] == [0, 0, 0, 0],
        _ => crate::win32::theme::mode() == crate::win32::theme::Mode::Dark,
    }
}

/// ShouldAppsUseDarkMode as Windows answers it (scripts/windows-oracle/
/// theme488.c): the user's `AppsUseLightTheme` (0: dark), unless the
/// program forced a mode with SetPreferredAppMode (force dark: yes, force
/// light: no). Windows Server 2022 reads the value on every call (as
/// here); Server 2025 keeps what it read until
/// RefreshImmersiveColorPolicyState, which programs call on the
/// "ImmersiveColorSet" broadcast before they ask, so both answer them the
/// same.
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

/// Whether OpenThemeData looks for a class's dark theme first, of every
/// class (theme2713, Server 2025, run 52463752755; the menus' menu2654,
/// run 52440826436): the program allowed or forced dark mode
/// (SetPreferredAppMode), programs are to use it, and the theme is opened
/// for no window or for one AllowDarkModeForWindow allowed. Not for another
/// window, and not in the dark app mode alone: a program that asked for
/// nothing has light menus. (LibreOffice, told of the dark mode and given
/// the light `ItemsView`, wrote near-white on white, #2713.)
fn dark_themes(shared: &crate::win32::SharedState, hwnd: u32) -> bool {
    let state = &shared.uxtheme;
    dark_mode_allowed_for_app(state.app_mode)
        && (hwnd == 0 || state.dark_windows.contains(&hwnd))
        && should_apps_use_dark_mode(state.app_mode, user_wants_dark_in(shared, "AppsUseLightTheme"))
}

/// Call an [`ordinal_name`] function.
pub fn dispatch_ordinal(ctx: &ApiContext, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = ordinal_arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let window = |hwnd: u32| hwnd != 0 && (crate::win32::user::is_window(ctx, hwnd) || crate::win32::xmsg::other_process(ctx, hwnd).is_some());
    let value = match name {
        // (No result: the registry is read on every call.)
        "#104 RefreshImmersiveColorPolicyState" | "#136 FlushMenuThemes" => 0,
        "#132 ShouldAppsUseDarkMode" => {
            let mode = ctx.shared.borrow().uxtheme.app_mode;
            u32::from(should_apps_use_dark_mode(mode, user_wants_dark(ctx, "AppsUseLightTheme")))
        }
        // The taskbar's and the shell's: whatever the program's mode.
        "#138 ShouldSystemUseDarkMode" => u32::from(user_wants_dark(ctx, "SystemUsesLightTheme")),
        "#139 IsDarkModeAllowedForApp" => u32::from(dark_mode_allowed_for_app(ctx.shared.borrow().uxtheme.app_mode)),
        // The mode before (any value is kept, as given).
        "#135 SetPreferredAppMode" => core::mem::replace(&mut ctx.shared.borrow_mut().uxtheme.app_mode, args[0]),
        // (window, allow): whether it was allowed before (any value but
        // 0 allows); no window: FALSE, ERROR_INVALID_WINDOW_HANDLE.
        "#133 AllowDarkModeForWindow" => {
            if !window(args[0]) {
                ctx.shared.borrow_mut().last_error = 1400;
                return Some(ApiOutcome::new(0, count));
            }
            let windows = &mut ctx.shared.borrow_mut().uxtheme.dark_windows;
            let before = windows.contains(&args[0]);
            if args[1] != 0 {
                windows.insert(args[0]);
            } else {
                windows.remove(&args[0]);
            }
            u32::from(before)
        }
        // Only while the program allows dark mode; then a window
        // AllowDarkModeForWindow allowed, or none (NULL).
        "#137 IsDarkModeAllowedForWindow" => {
            let state = &ctx.shared.borrow().uxtheme;
            u32::from(dark_mode_allowed_for_app(state.app_mode) && (args[0] == 0 || state.dark_windows.contains(&args[0])))
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsThemeActive" | "IsAppThemed" | "IsCompositionActive" | "GetThemeAppProperties" | "BufferedPaintInit"
        | "BufferedPaintUnInit" => 0,
        "CloseThemeData" | "GetWindowTheme" | "SetThemeAppProperties" | "EnableTheming" | "IsThemeDialogTextureEnabled"
        | "GetBufferedPaintDC" | "GetBufferedPaintTargetDC" | "BufferedPaintStopAllAnimations" => 1,
        "EndBufferedPaint" | "GetBufferedPaintTargetRect" | "BufferedPaintClear" | "BufferedPaintRenderAnimation"
        | "EndBufferedAnimation" => 2,
        "GetBufferedPaintBits" | "BufferedPaintSetAlpha" => 3,
        "BeginBufferedPaint" => 5,
        "BeginBufferedAnimation" => 8,
        "OpenThemeData" | "EnableThemeDialogTexture" | "GetThemeSysColor" | "GetThemeSysColorBrush" | "GetThemeSysSize"
        | "GetThemeSysBool" => 2,
        "OpenThemeDataEx" | "OpenThemeDataForDpi" | "SetWindowTheme" | "IsThemePartDefined"
        | "IsThemeBackgroundPartiallyTransparent" | "DrawThemeParentBackground" | "GetThemeSysFont" | "GetThemeSysInt" => 3,
        "DrawThemeParentBackgroundEx" | "GetThemeSysString" | "GetThemeDocumentationProperty" | "SetWindowThemeAttribute" => 4,
        "GetThemeColor" | "GetThemeInt" | "GetThemeBool" | "GetThemeEnumValue" | "GetThemePosition" | "GetThemeRect"
        | "GetThemeIntList" | "GetThemePropertyOrigin" | "GetThemeTextMetrics" => 5,
        "DrawThemeBackground" | "DrawThemeBackgroundEx" | "GetThemeBackgroundContentRect" | "GetThemeBackgroundExtent"
        | "GetThemeBackgroundRegion" | "GetThemeMetric" | "GetThemeFont" | "GetThemeString" | "GetThemeFilename"
        | "GetThemeTransitionDuration" | "GetCurrentThemeName" | "GetThemeBitmap" => 6,
        "GetThemeStream" => 7,
        "GetThemePartSize" | "GetThemeMargins" | "DrawThemeIcon" => 7,
        "DrawThemeEdge" => 8,
        "DrawThemeText" | "DrawThemeTextEx" | "GetThemeTextExtent" => 9,
        // (theme, hdc, part, state, options, rect, region, POINT, &code)
        "HitTestThemeBackground" => 10,
        _ => return None,
    })
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

fn wide_string(memory: &mut dyn GuestMemory, va: u64) -> String {
    if va == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))
}

/// Write `text` with its NUL into a buffer of `capacity` characters.
fn write_text(memory: &mut dyn GuestMemory, va: u64, capacity: u32, text: &str) -> u32 {
    if va == 0 {
        return E_POINTER;
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    if capacity == 0 {
        return E_INSUFFICIENT_BUFFER;
    }
    let shown = units.len().min(capacity as usize - 1);
    unicode::write_wide_at(memory, va, &units[..shown], true);
    if shown < units.len() {
        E_INSUFFICIENT_BUFFER
    } else {
        S_OK
    }
}

fn colorref(rgb: gfx::Rgb) -> u32 {
    gfx::rgb_to_colorref(rgb)
}

/// The look of a part, with state 0 meaning the first state: a dark
/// part of a sub-application variant in OTW's dark look (#1047).
fn part_look(theme: impl Into<Theme>, part: i32, state: i32) -> Option<Look> {
    let theme = theme.into();
    if !theme.class.own_look() && theme.class != Class::Menu {
        return look::role_look(theme.name(), part, state.max(1));
    }
    let look = look::look(theme.class, part, state.max(1));
    if !theme.dark(part, state) {
        // (A dark-mode check box's label is light, whatever its box is:
        // label2713, Server 2025; LibreOffice's plain labels take it.)
        return if theme.check_box_in_dark_mode(part) { look.map(|look| Look { text: look::dark(look).text, ..look }) } else { look };
    }
    if theme.class == Class::Menu {
        return look::menu_look(crate::win32::theme::menus(true), part, state.max(1)).or(look);
    }
    if theme.class == Class::Tooltip {
        return look::tooltip_look(&crate::win32::theme::DARK, part).or_else(|| Some(look::dark(Look::default())));
    }
    Some(look::dark(look.unwrap_or_default()))
}

/// Theme property ids (vssym32.h's TMT_*).
#[allow(dead_code)]
mod tmt {
    pub const BORDERCOLOR: u32 = 3801;
    pub const FILLCOLOR: u32 = 3802;
    pub const TEXTCOLOR: u32 = 3803;
    pub const EDGELIGHTCOLOR: u32 = 3804;
    pub const EDGEHIGHLIGHTCOLOR: u32 = 3805;
    pub const EDGESHADOWCOLOR: u32 = 3806;
    pub const EDGEDKSHADOWCOLOR: u32 = 3807;
    pub const EDGEFILLCOLOR: u32 = 3808;
    pub const GLYPHTEXTCOLOR: u32 = 3819;
    pub const FILLCOLORHINT: u32 = 3821;
    pub const BORDERCOLORHINT: u32 = 3822;
    pub const ACCENTCOLORHINT: u32 = 3823;
    pub const TEXTCOLORHINT: u32 = 3824;
    pub const ROUNDCORNERWIDTH: u32 = 2401;
    pub const ROUNDCORNERHEIGHT: u32 = 2402;
    pub const BORDERSIZE: u32 = 2403;
    pub const PROGRESSCHUNKSIZE: u32 = 2411;
    pub const PROGRESSSPACESIZE: u32 = 2412;
    pub const SIZINGMARGINS: u32 = 3601;
    pub const CONTENTMARGINS: u32 = 3602;
    pub const CAPTIONMARGINS: u32 = 3603;
    pub const TRANSPARENT: u32 = 2201;
    pub const BORDERONLY: u32 = 2203;
    pub const BGTYPE: u32 = 4001;
    pub const BORDERTYPE: u32 = 4002;
    pub const FILLTYPE: u32 = 4003;
    pub const SIZINGTYPE: u32 = 4004;
    pub const HALIGN: u32 = 4005;
    pub const CONTENTALIGNMENT: u32 = 4006;
    pub const VALIGN: u32 = 4007;
    pub const GLYPHTYPE: u32 = 4012;
    pub const FONT: u32 = 210;
    pub const CAPTIONFONT: u32 = 801;
    pub const MSGBOXFONT: u32 = 805;
    pub const ICONTITLEFONT: u32 = 806;
}

/// GetThemeColor's answer: a part's colour property, where Windows' style
/// has one ([`parts`], #2768).
pub fn theme_color(class: impl Into<Theme>, part: i32, state: i32, property: u32) -> Option<gfx::Rgb> {
    let class: Theme = class.into();
    let row = parts::find(class.name(), part, state)?;
    match property {
        tmt::BORDERCOLOR if row.border => {
            Some(part_look(class, part, state).and_then(|look| look.border).unwrap_or(if row.dark { crate::win32::theme::DARK.border } else { look::LINE }))
        }
        tmt::FILLCOLOR => match row.fill {
            parts::Fill::None => None,
            parts::Fill::Dark => Some(part_look(class, part, state).and_then(|look| look.fill).unwrap_or(crate::win32::theme::DARK.surface)),
            parts::Fill::Field => Some(look::look(class.class, part, state.max(1)).and_then(|look| look.fill).unwrap_or(look::FIELD)),
            parts::Fill::Face => Some(look::look(class.class, part, state.max(1)).and_then(|look| look.fill).unwrap_or(look::FACE_DISABLED)),
        },
        tmt::TEXTCOLOR if class.has_text_color(part, state) => {
            Some(part_look(class, part, state).map_or_else(|| look::ink_of(row.ink, class.dark(part, state)), |look| look.text))
        }
        // (The hints of a part Windows draws from images: [`hints`].)
        tmt::FILLCOLORHINT if hints::has(class.name(), part, hints::FILL) => {
            Some(part_look(class, part, state).and_then(|look| look.fill).unwrap_or(look::FIELD))
        }
        tmt::BORDERCOLORHINT if hints::has(class.name(), part, hints::BORDER) => {
            Some(part_look(class, part, state).and_then(|look| look.border.or(look.fill)).unwrap_or(look::LINE))
        }
        tmt::ACCENTCOLORHINT if hints::has(class.name(), part, hints::ACCENT) => Some(crate::win32::theme::accent()),
        tmt::EDGELIGHTCOLOR => Some(look::sys_color(22)),
        tmt::EDGEHIGHLIGHTCOLOR => Some(look::sys_color(20)),
        tmt::EDGESHADOWCOLOR => Some(look::sys_color(16)),
        tmt::EDGEDKSHADOWCOLOR => Some(look::sys_color(21)),
        tmt::EDGEFILLCOLOR => Some(look::sys_color(15)),
        _ => None,
    }
}

/// GetThemeInt's (and GetThemeMetric's) answer.
pub fn theme_int(class: impl Into<Theme>, part: i32, state: i32, property: u32) -> Option<i32> {
    let class: Theme = class.into();
    let look = part_look(class, part, state)?;
    match property {
        tmt::BORDERSIZE => Some(i32::from(look.border.is_some())),
        tmt::ROUNDCORNERWIDTH | tmt::ROUNDCORNERHEIGHT => Some(look.radius * 2),
        // Progress bars fill smoothly: one chunk is the whole bar's
        // height wide, with no space between chunks.
        tmt::PROGRESSCHUNKSIZE if class.class == Class::Progress => Some(8),
        tmt::PROGRESSSPACESIZE if class.class == Class::Progress => Some(0),
        _ => None,
    }
}

/// GetThemeEnumValue's answer.
pub fn theme_enum(class: impl Into<Theme>, part: i32, state: i32, property: u32) -> Option<i32> {
    let class: Theme = class.into();
    let look = part_look(class, part, state)?;
    match property {
        // BT_BORDERFILL, or BT_NONE for a part that draws nothing.
        tmt::BGTYPE => Some(if look.fill.is_none() && look.border.is_none() && look.glyph == look::Glyph::None { 2 } else { 1 }),
        // BT_RECT / BT_ROUNDRECT.
        tmt::BORDERTYPE => Some(i32::from(look.radius > 0)),
        // FT_SOLID, ST_STRETCH.
        tmt::FILLTYPE | tmt::SIZINGTYPE => Some(0),
        // HA_CENTER, CA_CENTER, VA_CENTER.
        tmt::HALIGN | tmt::VALIGN => Some(1),
        tmt::CONTENTALIGNMENT => Some(if matches!((class.class, part), (Class::Button, 1)) { 1 } else { 0 }),
        // GT_NONE: no image glyph.
        tmt::GLYPHTYPE => Some(0),
        _ => None,
    }
}

/// GetThemeBool's answer.
pub fn theme_bool(class: impl Into<Theme>, part: i32, state: i32, property: u32) -> Option<bool> {
    let class: Theme = class.into();
    let look = part_look(class, part, state)?;
    match property {
        tmt::TRANSPARENT => Some(look.partly_transparent()),
        tmt::BORDERONLY => Some(look.fill.is_none() && look.border.is_some()),
        _ => None,
    }
}

/// GetThemeMargins' answer (left, right, top, bottom): Windows' sizing
/// and content margins for the part, where it has them ([`parts`]).
pub fn theme_margins(class: impl Into<Theme>, part: i32, state: i32, property: u32) -> Option<(i32, i32, i32, i32)> {
    let class: Theme = class.into();
    let row = parts::find(class.name(), part, state)?;
    let wide = |m: [i16; 4]| (i32::from(m[0]), i32::from(m[1]), i32::from(m[2]), i32::from(m[3]));
    match property {
        tmt::CONTENTMARGINS => row.content.map(wide),
        tmt::SIZINGMARGINS => row.sizing.map(wide),
        tmt::CAPTIONMARGINS => Some((0, 0, 0, 0)),
        _ => None,
    }
}

/// GetThemePartSize's answer: TS_MIN (0), TS_TRUE (1) or TS_DRAW (2),
/// with the rectangle it will be drawn in, if given; Windows' sizes
/// ([`parts::size`]), or the HRESULT Windows fails with.
pub fn part_size(class: impl Into<Theme>, part: i32, state: i32, kind: u32, rect: Option<Rect>) -> Result<(i32, i32), u32> {
    let class: Theme = class.into();
    parts::size(class.name(), part, state, kind, rect.map(|r| (r.width(), r.height())))
}

/// The part's content margins (none: 0).
fn content_margins(class: impl Into<Theme>, part: i32, state: i32) -> (i32, i32, i32, i32) {
    let class: Theme = class.into();
    theme_margins(class, part, state, tmt::CONTENTMARGINS).unwrap_or_default()
}

/// Content rectangle: the bounds less the content margins.
pub fn content_rect(class: impl Into<Theme>, part: i32, state: i32, bounds: Rect) -> Rect {
    let class: Theme = class.into();
    let (l, r, t, b) = content_margins(class, part, state);
    Rect::new(bounds.left + l, bounds.top + t, bounds.right - r, bounds.bottom - b)
}

/// The rectangle around a content rectangle (GetThemeBackgroundExtent).
pub fn extent_rect(class: impl Into<Theme>, part: i32, state: i32, content: Rect) -> Rect {
    let class: Theme = class.into();
    let (l, r, t, b) = content_margins(class, part, state);
    Rect::new(content.left - l, content.top - t, content.right + r, content.bottom + b)
}

/// GetThemeFont(TMT_FONT): the part's font in Windows' style, as a
/// LOGFONTW written to `out` (the message font's, with the part's face,
/// height, weight and slant).
fn theme_font(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: impl Into<Theme>, part: i32, state: i32, property: u32, out: u64) -> u32 {
    let class: Theme = class.into();
    let Some((height, weight, italic)) = (property == tmt::FONT).then(|| parts::find(class.name(), part, state).and_then(|row| row.font)).flatten() else {
        return E_PROP_ID_UNSUPPORTED;
    };
    if out == 0 {
        return E_POINTER;
    }
    let result = sys_font(ctx, memory, tmt::MSGBOXFONT, out);
    if result != S_OK {
        return result;
    }
    // LOGFONTW (no pointers: the same in both layouts): lfHeight,
    // lfWeight at 16, lfItalic at 20, lfFaceName at 28.
    let _ = memory.write_u32_at(out, i32::from(height) as u32);
    let _ = memory.write_u32_at(out + 16, weight as u32);
    let _ = memory.write_bytes_at(out + 20, &[u8::from(italic)]);
    let mut face = [0u8; 64];
    for (i, unit) in parts::FONT_FACE.encode_utf16().enumerate() {
        face[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    let _ = memory.write_bytes_at(out + 28, &face);
    S_OK
}

/// Draw a part into the DC: its rectangle and clip rectangle in logical
/// coordinates.
/// `opaque`: the part's own image (DrawThemeBackground), alpha 255 where
/// drawn into a surface with an alpha byte.
fn draw_background(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, look: &Look, rect: Rect, clip: Option<Rect>, opaque: bool) {
    // (A border or a glyph of a part smaller than it may stick out.)
    let reach = |dctx: &gdi::DrawCtx| {
        let around = gdi::Reach::inside(dctx.rect(rect.left, rect.top, rect.right, rect.bottom)).wider(16);
        Some(clip.map_or(around, |c| around.within(dctx.rect(c.left, c.top, c.right, c.bottom))))
    };
    gdi::with_dc_in(ctx, memory, hdc, reach, |target, dctx| {
        let device = dctx.rect(rect.left, rect.top, rect.right, rect.bottom);
        let mut region = target.clip.clone();
        if let Some(clip) = clip {
            region = region.intersect_rect(&dctx.rect(clip.left, clip.top, clip.right, clip.bottom));
        }
        // Into a surface with an alpha byte (a 32-bit DIB section) the
        // part comes opaque where it is drawn, as Windows' style images
        // do (radio1970: 255 over a cleared buffer and over an opaque
        // one), not with GDI's alpha 0: Qt's windowsvista style draws its
        // radio buttons so, into its backing store or a cleared buffer
        // whose alpha it then reads (#1970, OBS Studio's wizard).
        // (A part that lets the ground through blends its alpha itself.)
        let alpha = opaque && target.surface.alpha && !(look.through && look.fill.is_some());
        let earlier = if alpha { target.surface.drawn.replace(vec![0; target.surface.pixels.len().div_ceil(64)]) } else { None };
        let mut painter = Painter { surface: target.surface, clip: region, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        draw::draw(&mut painter, look, device);
        if alpha {
            opaque_where_drawn(target.surface, earlier);
        }
    });
}

/// Alpha 255 on the pixels a part drew (noted in `surface.drawn`), then
/// the notes as they were before (`earlier`) and these with them.
fn opaque_where_drawn(surface: &mut gfx::Surface, earlier: Option<Vec<u64>>) {
    let Some(drawn) = surface.drawn.take() else { return };
    for (word_index, &word) in drawn.iter().enumerate() {
        let mut bits = word;
        while bits != 0 {
            let index = word_index * 64 + bits.trailing_zeros() as usize;
            bits &= bits - 1;
            if let Some(pixel) = surface.pixels.get_mut(index) {
                *pixel |= 0xFF00_0000;
            }
        }
    }
    surface.drawn = earlier.map(|mut old| {
        for (old, new) in old.iter_mut().zip(&drawn) {
            *old |= new;
        }
        old
    });
}

/// The look a `DrawThemeEdge` edge (BDR_* bits, BF_* sides) draws.
fn draw_edge(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, rect: Rect, edge: u32, flags: u32) -> Rect {
    const BF_LEFT: u32 = 1;
    const BF_TOP: u32 = 2;
    const BF_RIGHT: u32 = 4;
    const BF_BOTTOM: u32 = 8;
    const BF_MIDDLE: u32 = 0x800;
    // Flat: one line in the outline colour (sunken edges a little darker),
    // two for an edge with inner and outer parts, as OTW draws edges.
    let lines = (edge & 0x3 != 0) as i32 + (edge & 0xC != 0) as i32;
    let sunken = edge & 0x2 != 0 || edge & 0x8 != 0;
    let color = if sunken { look::LINE_HOT } else { look::LINE };
    let look = Look {
        fill: (flags & BF_MIDDLE != 0).then_some(look::FACE_DISABLED),
        border: Some(color),
        radius: 0,
        sides: [flags & BF_LEFT != 0, flags & BF_TOP != 0, flags & BF_RIGHT != 0, flags & BF_BOTTOM != 0],
        glyph: look::Glyph::None,
        glyph_color: color,
        round: false,
        through: false,
        text: look::INK,
    };
    if lines > 0 {
        draw_background(ctx, memory, hdc, &look, rect, None, false);
    }
    let inset = lines.min(1);
    let [l, t, r, b] = look.sides.map(i32::from);
    Rect::new(rect.left + l * inset, rect.top + t * inset, rect.right - r * inset, rect.bottom - b * inset)
}

/// DrawThemeText(Ex): the text in the part's colour (or `color`), with
/// GDI's DrawTextW. Returns DrawTextW's value.
#[allow(clippy::too_many_arguments)]
fn draw_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, color: gfx::Rgb, text: u64, count: u32, flags: u32, rect: u64) -> u32 {
    let old_color = call(ctx, memory, "GDI32.dll", "SetTextColor", &[hdc, colorref(color)]);
    let old_mode = call(ctx, memory, "GDI32.dll", "SetBkMode", &[hdc, 1]);
    // (The text and the rectangle whole: DrawTextW takes them so, #2085.)
    let whole = [u64::from(hdc), text, u64::from(count), rect, u64::from(flags)];
    let result = crate::win32::x64::as_call(ctx, &whole, || call(ctx, memory, "USER32.dll", "DrawTextW", &[hdc, text as u32, count, rect as u32, flags]));
    call(ctx, memory, "GDI32.dll", "SetBkMode", &[hdc, old_mode]);
    call(ctx, memory, "GDI32.dll", "SetTextColor", &[hdc, old_color]);
    result
}

/// DrawThemeParentBackground: the parent paints its background and client
/// area into `hdc`, shifted so that it lands under the child.
fn draw_parent_background(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, rect: Option<Rect>) -> u32 {
    let parent = call(ctx, memory, "USER32.dll", "GetParent", &[hwnd]);
    if parent == 0 {
        return S_OK;
    }
    let scratch = crate::win32::user::scratch(ctx, 16);
    if scratch == 0 {
        return E_INVALIDARG;
    }
    // The child's client origin in the parent's client coordinates.
    let _ = memory.write_bytes(scratch, &[0u8; 8]);
    call(ctx, memory, "USER32.dll", "MapWindowPoints", &[hwnd, parent, scratch, 1]);
    let dx = memory.read_u32(scratch).unwrap_or(0) as i32;
    let dy = memory.read_u32(scratch + 4).unwrap_or(0) as i32;
    let saved = call(ctx, memory, "GDI32.dll", "SaveDC", &[hdc]);
    if let Some(rect) = rect {
        call(ctx, memory, "GDI32.dll", "IntersectClipRect", &[hdc, rect.left as u32, rect.top as u32, rect.right as u32, rect.bottom as u32]);
    }
    call(ctx, memory, "GDI32.dll", "OffsetViewportOrgEx", &[hdc, (-dx) as u32, (-dy) as u32, 0]);
    const WM_ERASEBKGND: u32 = 0x14;
    const WM_PRINTCLIENT: u32 = 0x318;
    const PRF_CLIENT: u32 = 4;
    call(ctx, memory, "USER32.dll", "SendMessageW", &[parent, WM_ERASEBKGND, hdc, 0]);
    call(ctx, memory, "USER32.dll", "SendMessageW", &[parent, WM_PRINTCLIENT, hdc, PRF_CLIENT]);
    if saved != 0 {
        call(ctx, memory, "GDI32.dll", "RestoreDC", &[hdc, saved]);
    }
    crate::win32::user::free_scratch(ctx, scratch);
    S_OK
}

/// A system font (TMT_CAPTIONFONT..TMT_ICONTITLEFONT) as a LOGFONTW
/// written to `out`.
fn sys_font(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, out: u64) -> u32 {
    if !(tmt::CAPTIONFONT..=tmt::ICONTITLEFONT).contains(&id) {
        return E_INVALIDARG;
    }
    let scratch = crate::win32::user::scratch(ctx, 512);
    if scratch == 0 {
        return E_INVALIDARG;
    }
    let _ = memory.write_bytes(scratch, &[0u8; 512]);
    let offset = if id == tmt::ICONTITLEFONT {
        call(ctx, memory, "USER32.dll", "SystemParametersInfoW", &[0x1F, 92, scratch, 0]);
        0
    } else {
        let _ = memory.write_u32(scratch, 504);
        call(ctx, memory, "USER32.dll", "SystemParametersInfoW", &[0x29, 504, scratch, 0]);
        // NONCLIENTMETRICSW: caption, small caption, menu, status,
        // message fonts.
        [24, 124, 224, 316, 408][(id - tmt::CAPTIONFONT) as usize]
    };
    let font = memory.read_bytes(scratch + offset, 92).unwrap_or_default();
    let _ = memory.write_bytes_at(out, &font);
    crate::win32::user::free_scratch(ctx, scratch);
    S_OK
}

/// The positions the style has (GetThemePosition): Windows' answers
/// (theme488b's props, run 50533952270, the same on Server 2022 and
/// 2025), for every state of the parts: TMT_MINSIZE (3403), the scroll
/// bar's TMT_MINSIZE1..3 (3404..3406) and the window's
/// TMT_TEXTSHADOWOFFSET (3402).
const POSITIONS: &[(&str, &[i32], u32, (i32, i32))] = &[
    ("BUTTON", &[1, 6], 3403, (10, 5)),
    ("COMBOBOX", &[5], 3403, (10, 5)),
    ("PROGRESS", &[1, 2, 5, 11, 12], 3403, (10, 10)),
    ("PROGRESS", &[8], 3403, (127, 18)),
    ("SCROLLBAR", &[1], 3404, (17, 17)),
    ("SCROLLBAR", &[1], 3405, (21, 21)),
    ("SCROLLBAR", &[1], 3406, (26, 26)),
    ("WINDOW", &[0, 1, 2, 3, 5, 7, 8, 9, 10, 11, 12, 15, 16, 17, 18, 19, 20, 21, 22, 23, 29, 30, 31, 39], 3402, (0, 0)),
];

fn theme_position(class: impl Into<Theme>, part: i32, property: u32) -> Option<(i32, i32)> {
    let class: Theme = class.into();
    POSITIONS.iter().find(|(name, parts, id, _)| *name == class.name() && parts.contains(&part) && *id == property).map(|row| row.3)
}

/// A RECT at its whole address: a 64-bit program's may be above 4 GiB
/// (#2085), as the outs and texts below.
fn read_rect(memory: &mut dyn GuestMemory, va: u64) -> Option<Rect> {
    gdi::read_rect_at(memory, va)
}

fn write_int(memory: &mut dyn GuestMemory, va: u64, value: i32) -> u32 {
    if va == 0 || memory.write_u32_at(va, value as u32).is_none() {
        return E_POINTER;
    }
    S_OK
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
/// SetThemeAppProperties(0) came first (theme1082's props0: IsAppThemed
/// stayed 0 through the window and a later SetThemeAppProperties(3)).
pub fn window_made(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    if shared.uxtheme.app_properties != Some(0) {
        shared.uxtheme.loaded = true;
    }
}

/// Whether window `hwnd`, one of OTW's own controls, draws through the
/// theme's parts (#488): the program is themed and the window was not
/// themed off (`SetWindowTheme(hwnd, L"", L"")`). Its layout is comctl32
/// 6's either way.
pub fn draws_themed(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().uxtheme.window_themed(hwnd)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let int = |i: usize| args[i] as i32;
    // A pointer whole: a 64-bit program's may be above 4 GiB (#2085).
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    // What a theme handle (argument 0) opened.
    let class = || theme_of(args[0]);
    let value = match name {
        // (High contrast: no theme, as Windows, #1051.) The visual style
        // is active for a program without comctl32 6 too (theme1080, #1080).
        "IsThemeActive" => {
            load(ctx);
            u32::from(!crate::win32::access::high_contrast())
        }
        // Whether the theme is loaded in the process, not comctl32 6
        // (theme1082, #1082).
        "IsAppThemed" => u32::from(ctx.shared.borrow().uxtheme.loaded && !crate::win32::access::high_contrast()),
        // (Desktop composition is always on, as since Windows 8.) It
        // loads the theme: theme488b asked it first (MSVC evaluates
        // printf's arguments right to left) and IsAppThemed said 1 next.
        "IsCompositionActive" => {
            load(ctx);
            1
        }
        "BufferedPaintInit" | "BufferedPaintUnInit" | "BufferedPaintStopAllAnimations" => S_OK,
        "BeginBufferedPaint" => buffered::begin(ctx, memory, args),
        "EndBufferedPaint" => buffered::end(ctx, memory, args[0], args[1] != 0, false),
        "GetBufferedPaintDC" => buffered::dc(ctx, args[0], false),
        "GetBufferedPaintTargetDC" => buffered::dc(ctx, args[0], true),
        "GetBufferedPaintTargetRect" => buffered::target_rect(ctx, memory, args[0], w(1)),
        "GetBufferedPaintBits" => buffered::bits(ctx, memory, args[0], w(1), w(2)),
        "BufferedPaintClear" => buffered::set_pixels(ctx, memory, args[0], w(1), None),
        "BufferedPaintSetAlpha" => buffered::set_pixels(ctx, memory, args[0], w(1), Some(args[2] as u8)),
        // No animations: the new state is shown at once (#2831), and
        // there is none to draw.
        "BeginBufferedAnimation" => animation::begin(ctx, memory, args),
        "EndBufferedAnimation" => buffered::end(ctx, memory, args[0], args[1] != 0, true),
        "BufferedPaintRenderAnimation" => 0,
        "GetThemeAppProperties" => ctx.shared.borrow().uxtheme.app_properties(),
        "SetThemeAppProperties" => {
            ctx.shared.borrow_mut().uxtheme.app_properties = Some(args[0] & STAP_ALL);
            0
        }
        "EnableTheming" => S_OK,
        "EnableThemeDialogTexture" => texture::enable(ctx, args[0], args[1]),
        "IsThemeDialogTextureEnabled" => texture::is_enabled(ctx, args[0]),
        "OpenThemeData" | "OpenThemeDataEx" | "OpenThemeDataForDpi" => {
            load(ctx);
            let hwnd = args[0];
            let list = wide_string(memory, w(1));
            let opened = {
                let shared = ctx.shared.borrow();
                let state = &shared.uxtheme;
                let list = state.class_list(hwnd, &list);
                let allowed = state.app_properties() & STAP_ALLOW_CONTROLS != 0 && !state.unthemed_windows.contains(&hwnd);
                let app = state.window_names.get(&hwnd).and_then(|(app, _)| app.as_deref());
                if allowed { theme_in_list(&list, app, dark_themes(&shared, hwnd)) } else { None }
            };
            let opened = opened.map(Theme::handle);
            // High contrast: no theme opens, and no error says why (Windows,
            // theme488b's hc, #1051).
            if crate::win32::access::high_contrast() {
                return ok(0);
            }
            match opened {
                Some(theme) => {
                    if hwnd != 0 {
                        ctx.shared.borrow_mut().uxtheme.window_themes.insert(hwnd, theme);
                    }
                    theme
                }
                None => {
                    ctx.shared.borrow_mut().last_error = 1168; // ERROR_NOT_FOUND
                    0
                }
            }
        }
        "CloseThemeData" => S_OK,
        // (High contrast: the controls opened none again, #1051.)
        "GetWindowTheme" if crate::win32::access::high_contrast() => 0,
        "GetWindowTheme" => ctx.shared.borrow().uxtheme.window_themes.get(&args[0]).copied().unwrap_or(0),
        "SetWindowTheme" => {
            let name = |memory: &mut dyn GuestMemory, va: u64| (va != 0).then(|| wide_string(memory, va));
            let (app, ids) = (name(memory, w(1)), name(memory, w(2)));
            set_window_theme(ctx, memory, args[0], app, ids)
        }
        "SetWindowThemeAttribute" => options::set(ctx, memory, args[0], args[1], w(2), args[3]),
        // Windows' parts (the state is not looked at).
        "IsThemePartDefined" => u32::from(class().is_some_and(|class| parts::defined(class.name(), int(1)))),
        "IsThemeBackgroundPartiallyTransparent" => {
            u32::from(class().and_then(|class| part_look(class, int(1), int(2))).is_none_or(|look| look.partly_transparent()))
        }
        "DrawThemeBackground" | "DrawThemeBackgroundEx" => {
            let Some(class) = class() else { return ok(E_HANDLE) };
            let Some(rect) = read_rect(memory, w(4)) else { return ok(E_POINTER) };
            let clip = if name == "DrawThemeBackground" {
                read_rect(memory, w(5))
            } else if w(5) != 0 && memory.read_u32_at(w(5) + 4).unwrap_or(0) & 1 != 0 {
                // DTBGOPTS { dwSize, dwFlags, rcClip } (no pointer: the
                // same in both layouts, 24 bytes): DTBG_CLIPRECT.
                read_rect(memory, w(5) + 8)
            } else {
                None
            };
            match part_look(class, int(2), int(3)) {
                Some(look) => {
                    draw_background(ctx, memory, args[1], &look, rect, clip, true);
                    S_OK
                }
                None => E_PROP_ID_UNSUPPORTED,
            }
        }
        "DrawThemeParentBackground" | "DrawThemeParentBackgroundEx" => {
            let rect = read_rect(memory, if name == "DrawThemeParentBackground" { w(2) } else { w(3) });
            draw_parent_background(ctx, memory, args[0], args[1], rect)
        }
        "DrawThemeEdge" => {
            // (theme, hdc, part, state, rect, edge, flags, &content)
            let Some(rect) = read_rect(memory, w(4)) else { return ok(E_POINTER) };
            let content = draw_edge(ctx, memory, args[1], rect, args[5], args[6]);
            if w(7) != 0 {
                let _ = gdi::write_rect_at(memory, w(7), content);
            }
            S_OK
        }
        "DrawThemeIcon" => {
            // (theme, hdc, part, state, rect, image list, index)
            let Some(rect) = read_rect(memory, w(4)) else { return ok(E_POINTER) };
            // (An image list above 4 GiB is none of OTW's: none drawn, not
            // the one at its low half, Round 20 of #2028.)
            let list = u32::try_from(w(5)).unwrap_or(0);
            call(ctx, memory, "COMCTL32.dll", "ImageList_Draw", &[list, args[6], args[1], rect.left as u32, rect.top as u32, 1]); // guard: values (the index, the DC)
            S_OK
        }
        "DrawThemeText" | "DrawThemeTextEx" => {
            // DrawThemeText(theme, hdc, part, state, text, count, flags,
            // flags2, rect); DrawThemeTextEx(theme, hdc, part, state, text,
            // count, flags, rect, DTTOPTS*). As Windows does it (theme488b's
            // textex, run 50533952270): in the part's text colour and, a
            // part with a font of its own (TEXTSTYLE's), that font;
            // DrawThemeText's DTT_GRAYED changes nothing.
            let Some(class) = class() else { return ok(E_HANDLE) };
            let (part, state) = (int(2), int(3));
            let look = part_look(class, part, state);
            let mut color = look.map_or(look::INK, |look| look.text);
            let rect = if name == "DrawThemeText" { w(8) } else { w(7) };
            let mut border = None;
            let mut measures = false;
            if name == "DrawThemeTextEx" && w(8) != 0 {
                // DTTOPTS { dwSize, dwFlags, crText, crBorder, crShadow,
                // iTextShadowType, ptShadowOffset, iBorderSize, iFontPropId,
                // iColorPropId, ... }: a wrong size is E_FAIL, nothing drawn.
                // (The fields read are before pfnDrawTextCallback, the
                // first pointer: at the same offsets in both layouts.)
                let at = w(8);
                let field = |memory: &mut dyn GuestMemory, offset: u64| memory.read_u32_at(at + offset).unwrap_or(0);
                if field(memory, 0) < 64 {
                    return ok(E_FAIL);
                }
                let options = field(memory, 4);
                // DTT_COLORPROP: the colour property `iColorPropId`, where
                // the part has it (else the part's text colour, as for a
                // push button asked for TMT_FILLCOLOR).
                if options & DTT_COLORPROP != 0 {
                    if let Some(c) = theme_color(class, part, state, field(memory, 40)) {
                        color = c;
                    }
                }
                if options & DTT_TEXTCOLOR != 0 {
                    color = gfx::colorref_to_rgb(field(memory, 8));
                }
                // DTT_BORDERSIZE: an outline a pixel round the text, in
                // crBorder (DTT_BORDERCOLOR; black without).
                if options & DTT_BORDERSIZE != 0 && field(memory, 32) as i32 > 0 {
                    border = Some(if options & DTT_BORDERCOLOR != 0 { gfx::colorref_to_rgb(field(memory, 12)) } else { 0 });
                }
                // (DTT_CALCRECT without DT_CALCRECT draws as without it, and
                // the rectangle is left as it was; a shadow, a glow,
                // DTT_COMPOSITED's alpha are not drawn; DTT_STATEID,
                // DTT_APPLYOVERLAY and DTT_CALLBACK change nothing on
                // Windows.)
                measures = options & DTT_CALCRECT != 0;
            }
            if rect == 0 {
                return ok(E_POINTER);
            }
            // DT_CALCRECT: nothing drawn, the rectangle left as it was, or
            // with DTT_CALCRECT the text's (as DTTOPTS is documented; not
            // measured together): how the VCL measures a menu's item, and
            // HeidiSQL's was cut to three letters (#2814).
            if args[6] & 0x400 != 0 {
                if !measures {
                    return ok(S_OK);
                }
                border = None;
            }
            let font = parts::find(class.name(), part, state).and_then(|row| row.font).map(|_| {
                let lf = crate::win32::user::scratch(ctx, 92);
                theme_font(ctx, memory, class, part, state, tmt::FONT, u64::from(lf));
                let font = call(ctx, memory, "GDI32.dll", "CreateFontIndirectW", &[lf]);
                crate::win32::user::free_scratch(ctx, lf);
                let old = call(ctx, memory, "GDI32.dll", "SelectObject", &[args[1], font]);
                (font, old)
            });
            if let Some(border) = border {
                // The text at the eight places a pixel round, then itself.
                let Some(at) = read_rect(memory, rect) else { return ok(E_POINTER) };
                let moved = crate::win32::user::scratch(ctx, 16);
                for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let _ = gdi::write_rect(memory, moved, Rect::new(at.left + dx, at.top + dy, at.right + dx, at.bottom + dy));
                    draw_text(ctx, memory, args[1], border, w(4), args[5], args[6], u64::from(moved));
                }
                crate::win32::user::free_scratch(ctx, moved);
            }
            draw_text(ctx, memory, args[1], color, w(4), args[5], args[6], rect);
            if let Some((font, old)) = font {
                call(ctx, memory, "GDI32.dll", "SelectObject", &[args[1], old]);
                call(ctx, memory, "GDI32.dll", "DeleteObject", &[font]);
            }
            S_OK
        }
        "GetThemeTextExtent" => {
            // (theme, hdc, part, state, text, count, flags, &bounds,
            // &extent): DrawTextW measuring (DT_CALCRECT).
            let Some(out) = (w(8) != 0).then_some(w(8)) else { return ok(E_POINTER) };
            let bounds = read_rect(memory, w(7)).unwrap_or_default();
            let _ = gdi::write_rect_at(memory, out, bounds);
            // (The text and the extent whole, as DrawTextW takes them.)
            let measure = [u64::from(args[1]), w(4), u64::from(args[5]), out, u64::from(args[6] | 0x400)];
            crate::win32::x64::as_call(ctx, &measure, || call(ctx, memory, "USER32.dll", "DrawTextW", &[args[1], args[4], args[5], out as u32, args[6] | 0x400]));
            S_OK
        }
        "GetThemeTextMetrics" => {
            // (The TEXTMETRICW whole, as GetTextMetricsW takes it.)
            let metrics = [u64::from(args[1]), w(4)];
            if crate::win32::x64::as_call(ctx, &metrics, || call(ctx, memory, "GDI32.dll", "GetTextMetricsW", &[args[1], args[4]])) != 0 {
                S_OK
            } else {
                E_INVALIDARG
            }
        }
        "GetThemeBackgroundContentRect" | "GetThemeBackgroundExtent" => {
            let Some(class) = class() else { return ok(E_HANDLE) };
            let Some(rect) = read_rect(memory, w(4)) else { return ok(E_POINTER) };
            let out = if name == "GetThemeBackgroundContentRect" {
                content_rect(class, int(2), int(3), rect)
            } else {
                extent_rect(class, int(2), int(3), rect)
            };
            if gdi::write_rect_at(memory, w(5), out).is_none() {
                return ok(E_POINTER);
            }
            S_OK
        }
        "GetThemeBackgroundRegion" => {
            let Some(rect) = read_rect(memory, w(4)) else { return ok(E_POINTER) };
            let region = call(ctx, memory, "GDI32.dll", "CreateRectRgn", &[rect.left as u32, rect.top as u32, rect.right as u32, rect.bottom as u32]);
            let _ = memory.write_ptr_at(w(5), u64::from(region));
            S_OK
        }
        "HitTestThemeBackground" => {
            // HTCLIENT inside the rectangle, HTNOWHERE outside. A 64-bit
            // program passes the POINT in one argument (x64::split_args
            // splits it in two here, and lays its whole arguments out
            // alike): its rectangle and &code, whole (#2085, #2094).
            let (rect_at, code_at) = (w(5), w(9));
            let Some(rect) = read_rect(memory, rect_at) else { return ok(E_POINTER) };
            let inside = rect.contains(int(7), int(8));
            if code_at != 0 {
                let _ = memory.write_bytes_at(code_at, &u16::from(inside).to_le_bytes());
            }
            S_OK
        }
        "GetThemePartSize" => {
            // (theme, hdc, part, state, rect, TS_*, &SIZE)
            let Some(class) = class() else { return ok(E_HANDLE) };
            match part_size(class, int(2), int(3), args[5], read_rect(memory, w(4))) {
                Ok((width, height)) => {
                    let _ = memory.write_u32_at(w(6), width as u32);
                    let _ = memory.write_u32_at(w(6) + 4, height as u32);
                    S_OK
                }
                Err(error) => error,
            }
        }
        "GetThemeMargins" => {
            // (theme, hdc, part, state, property, rect, &MARGINS)
            let Some(class) = class() else { return ok(E_HANDLE) };
            let margins = theme_margins(class, int(2), int(3), args[4]);
            let (l, r, t, b) = margins.unwrap_or((0, 0, 0, 0));
            let mut bytes = Vec::with_capacity(16);
            for value in [l, r, t, b] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            // (MARGINS: four ints, the same in both layouts.)
            if w(6) == 0 || memory.write_bytes_at(w(6), &bytes).is_none() {
                return ok(E_POINTER);
            }
            if margins.is_some() { S_OK } else { E_PROP_ID_UNSUPPORTED }
        }
        "GetThemeColor" => {
            let Some(class) = class() else { return ok(E_HANDLE) };
            match theme_color(class, int(1), int(2), args[3]) {
                Some(color) => write_int(memory, w(4), colorref(color) as i32),
                None => E_PROP_ID_UNSUPPORTED,
            }
        }
        "GetThemeInt" | "GetThemeMetric" => {
            let Some(class) = class() else { return ok(E_HANDLE) };
            // GetThemeMetric has the DC second.
            let (part, state, property, out) = if name == "GetThemeInt" { (1, 2, 3, 4) } else { (2, 3, 4, 5) };
            match theme_int(class, int(part), int(state), args[property]) {
                Some(value) => write_int(memory, w(out), value),
                None => E_PROP_ID_UNSUPPORTED,
            }
        }
        "GetThemeEnumValue" => {
            let Some(class) = class() else { return ok(E_HANDLE) };
            match theme_enum(class, int(1), int(2), args[3]) {
                Some(value) => write_int(memory, w(4), value),
                None => E_PROP_ID_UNSUPPORTED,
            }
        }
        "GetThemeBool" => {
            let Some(class) = class() else { return ok(E_HANDLE) };
            match theme_bool(class, int(1), int(2), args[3]) {
                Some(value) => write_int(memory, w(4), i32::from(value)),
                None => E_PROP_ID_UNSUPPORTED,
            }
        }
        "GetThemePropertyOrigin" => {
            // PO_PART (2) where the part has the property, PO_NOTFOUND (4).
            let Some(class) = class() else { return ok(E_HANDLE) };
            let (part, state, property) = (int(1), int(2), args[3]);
            let found = theme_color(class, part, state, property).is_some()
                || theme_int(class, part, state, property).is_some()
                || theme_enum(class, part, state, property).is_some()
                || theme_bool(class, part, state, property).is_some()
                || theme_margins(class, part, state, property).is_some();
            write_int(memory, w(4), if found { 2 } else { 4 })
        }
        // (theme, hdc, part, state, property, &LOGFONTW).
        "GetThemeFont" => {
            let Some(class) = class() else { return ok(E_HANDLE) };
            theme_font(ctx, memory, class, int(2), int(3), args[4], w(5))
        }
        // (theme, part, state, property, &POINT): the sizes the style
        // gives as positions (#488).
        "GetThemePosition" => {
            let Some(class) = class() else { return ok(E_HANDLE) };
            match theme_position(class, int(1), args[3]) {
                Some((x, y)) => {
                    if w(4) == 0 || memory.write_bytes_at(w(4), &[x.to_le_bytes(), y.to_le_bytes()].concat()).is_none() {
                        return ok(E_POINTER);
                    }
                    S_OK
                }
                None => E_PROP_ID_UNSUPPORTED,
            }
        }
        // Windows answers these for any property, reading whatever is
        // stored as the type asked for; OTW's style has none of these
        // types. Its parts are drawn, not bitmaps: GetThemeBitmap is
        // E_INVALIDARG, as Windows' for a part drawn without one.
        "GetThemeRect" | "GetThemeIntList" | "GetThemeString" | "GetThemeFilename" | "GetThemeStream" => {
            if class().is_none() {
                return ok(E_HANDLE);
            }
            E_PROP_ID_UNSUPPORTED
        }
        "GetThemeBitmap" => {
            if class().is_none() {
                return ok(E_HANDLE);
            }
            E_INVALIDARG
        }
        // (theme, TMT_MINCOLORDEPTH, &value): 15 as Windows'.
        "GetThemeSysInt" => match args[1] {
            1301 => write_int(memory, w(2), 15),
            _ => E_INVALIDARG,
        },
        // (theme, TMT_CSSNAME..TMT_ALIAS, buffer, length): OTW's style
        // names no files: empty.
        "GetThemeSysString" => match args[1] {
            1401..=1404 => {
                if w(2) == 0 || args[3] == 0 {
                    return ok(E_INVALIDARG);
                }
                let _ = memory.write_bytes_at(w(2), &[0, 0]);
                S_OK
            }
            _ => E_INVALIDARG,
        },
        "GetThemeTransitionDuration" => {
            // (theme, part, from, to, property, &duration): no animation.
            write_int(memory, w(5), 0)
        }
        "GetThemeSysColor" => colorref(look::sys_color(args[1])),
        "GetThemeSysColorBrush" => call(ctx, memory, "USER32.dll", "GetSysColorBrush", &[args[1]]),
        "GetThemeSysSize" => call(ctx, memory, "USER32.dll", "GetSystemMetrics", &[args[1]]),
        // TMT_FLATMENUS and the others: off.
        "GetThemeSysBool" => 0,
        "GetThemeSysFont" => {
            if w(2) == 0 {
                return ok(E_POINTER);
            }
            sys_font(ctx, memory, args[1], w(2))
        }
        "GetCurrentThemeName" => {
            let mut result = S_OK;
            for (at, size, text) in [(w(0), args[1], THEME_FILE), (w(2), args[3], "NormalColor"), (w(4), args[5], "NormalSize")] {
                if at != 0 {
                    let written = write_text(memory, at, size, text);
                    if result == S_OK {
                        result = written;
                    }
                }
            }
            result
        }
        "GetThemeDocumentationProperty" => {
            // (theme file, property, buffer, size)
            let property = wide_string(memory, w(1)).to_ascii_lowercase();
            let text = match property.as_str() {
                "displayname" => DISPLAY_NAME,
                "author" | "company" => "OTW",
                "tooltip" | "description" => "OTW's built-in visual style",
                "version" => "1.0",
                "copyright" | "url" => "",
                _ => return ok(E_PROP_ID_UNSUPPORTED),
            };
            write_text(memory, w(2), args[3], text)
        }
        _ => return None,
    };
    ok(value)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod animation_tests;

#[cfg(test)]
mod calcrect_tests;

#[cfg(test)]
mod radio_tests;

#[cfg(test)]
mod ordinal_tests;

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod dark_tests;
#[cfg(test)]
mod menu_tests;
#[cfg(test)]
mod bar_tests;
#[cfg(test)]
mod colour_tests;
