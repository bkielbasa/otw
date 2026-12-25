//! The accessibility settings (#553): high contrast, sticky keys,
//! animations in windows ("reduce motion") and how long notices stay
//! ("show notifications for"). The shell's quick settings switch them;
//! programs see them as on Windows, measured on Windows Server 2022 and
//! 2025 (`scripts/windows-oracle/access553.c`, kept as
//! `testdata/access553-windows.txt`):
//!
//! - `SystemParametersInfo` answers SPI_GETHIGHCONTRAST (a HIGHCONTRAST
//!   whose `cbSize` must be right, `uiParam` not looked at),
//!   SPI_GETSTICKYKEYS (the same with STICKYKEYS), SPI_GETCLIENTAREAANIMATION
//!   (a BOOL) and SPI_GETMESSAGEDURATION (a ULONG of seconds); a NULL
//!   pvParam fails the last two with ERROR_NOACCESS. Their SET actions
//!   change what is answered; SPIF_UPDATEINIFILE keeps it, SPIF_SENDCHANGE
//!   with it tells every top-level window WM_SETTINGCHANGE with wParam the
//!   SET action and lParam an empty string (`user::tell_setting_change`;
//!   SPIF_SENDCHANGE alone tells nobody, spi1226).
//! - High contrast also sends WM_SYSCOLORCHANGE, and the system colours
//!   (GetSysColor) become those of the "High Contrast Black" scheme. The
//!   visual style is off while it is on (uxtheme answers no theme and
//!   OTW's controls draw classic, in its colours) and WM_THEMECHANGED
//!   says so (#1051).
//! - Kept where Windows keeps them, under the user's key: `Flags` (REG_SZ,
//!   in decimal) of `Control Panel\Accessibility\HighContrast` and
//!   `...\StickyKeys`, with `High Contrast Scheme`; `MessageDuration`
//!   (REG_DWORD) of `Control Panel\Accessibility`; and bit 1 of byte 4 of
//!   `Control Panel\Desktop` `UserPreferencesMask` (REG_BINARY) for the
//!   animations. A program's write of the registry alone changes nothing
//!   until the next log-on (measured for MessageDuration).
//! - Keys a program types (SendInput) pass sticky keys by: with sticky
//!   keys on, Windows typed them as if it were off (measured), so only the
//!   keyboard's keys latch (`keymap::Sticky` in the desktop).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

pub const SPI_GETSTICKYKEYS: u32 = 0x3A;
pub const SPI_SETSTICKYKEYS: u32 = 0x3B;
pub const SPI_GETHIGHCONTRAST: u32 = 0x42;
pub const SPI_SETHIGHCONTRAST: u32 = 0x43;
pub const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
pub const SPI_SETCLIENTAREAANIMATION: u32 = 0x1043;
pub const SPI_GETMESSAGEDURATION: u32 = 0x2016;
pub const SPI_SETMESSAGEDURATION: u32 = 0x2017;

const SPIF_UPDATEINIFILE: u32 = 1;

/// HIGHCONTRAST's and STICKYKEYS' "on" flag.
pub const HCF_HIGHCONTRASTON: u32 = 1;
pub const SKF_STICKYKEYSON: u32 = 1;
/// STICKYKEYS: pressing a modifier and another key together turns sticky
/// keys off; pressing a modifier twice locks it.
pub const SKF_TRISTATE: u32 = 0x80;
pub const SKF_TWOKEYSOFF: u32 = 0x100;

/// The flags Windows starts with ("126" and "510" in the registry):
/// everything available, nothing on.
pub const HIGH_CONTRAST_FLAGS: u32 = 0x7E;
pub const STICKY_KEYS_FLAGS: u32 = 0x1FE;
/// "Show notifications for", in seconds, unless the user chose.
pub const MESSAGE_SECONDS: u32 = 5;
/// The scheme high contrast turns on when none was chosen (Windows' name).
pub const HIGH_CONTRAST_SCHEME: &str = "High Contrast Black";

pub const ACCESSIBILITY: &str = "Control Panel\\Accessibility";
pub const HIGH_CONTRAST_KEY: &str = "Control Panel\\Accessibility\\HighContrast";
pub const STICKY_KEYS_KEY: &str = "Control Panel\\Accessibility\\StickyKeys";
pub const DESKTOP_KEY: &str = "Control Panel\\Desktop";
/// Which byte and bit of `UserPreferencesMask` are client-area animation.
const ANIMATION_BYTE: usize = 4;
const ANIMATION_BIT: u8 = 0x02;

const REG_SZ: u32 = 1;
const REG_BINARY: u32 = 3;
const REG_DWORD: u32 = 4;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_SYSCOLORCHANGE: u32 = 0x0015;
const ERROR_NOACCESS: u32 = 998;

/// The settings, as programs read them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// HIGHCONTRAST's dwFlags (HCF_HIGHCONTRASTON: on).
    pub high_contrast: u32,
    /// STICKYKEYS' dwFlags (SKF_STICKYKEYSON: on).
    pub sticky_keys: u32,
    /// Animations in windows (SPI_GETCLIENTAREAANIMATION); off is
    /// "reduce motion".
    pub animation: bool,
    /// How long a notice stays, in seconds.
    pub message_seconds: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { high_contrast: HIGH_CONTRAST_FLAGS, sticky_keys: STICKY_KEYS_FLAGS, animation: true, message_seconds: MESSAGE_SECONDS }
    }
}

impl Settings {
    pub fn high_contrast_on(&self) -> bool {
        self.high_contrast & HCF_HIGHCONTRASTON != 0
    }

    pub fn sticky_keys_on(&self) -> bool {
        self.sticky_keys & SKF_STICKYKEYSON != 0
    }

    pub fn with_high_contrast(self, on: bool) -> Self {
        Self { high_contrast: flag(self.high_contrast, HCF_HIGHCONTRASTON, on), ..self }
    }

    pub fn with_sticky_keys(self, on: bool) -> Self {
        Self { sticky_keys: flag(self.sticky_keys, SKF_STICKYKEYSON, on), ..self }
    }

    /// The SET actions whose value differs from `before` (in the order
    /// programs are told).
    pub fn changes(&self, before: &Settings) -> Vec<u32> {
        let mut changes = Vec::new();
        if self.high_contrast != before.high_contrast {
            changes.push(SPI_SETHIGHCONTRAST);
        }
        if self.sticky_keys != before.sticky_keys {
            changes.push(SPI_SETSTICKYKEYS);
        }
        if self.animation != before.animation {
            changes.push(SPI_SETCLIENTAREAANIMATION);
        }
        if self.message_seconds != before.message_seconds {
            changes.push(SPI_SETMESSAGEDURATION);
        }
        changes
    }
}

fn flag(flags: u32, bit: u32, on: bool) -> u32 {
    if on {
        flags | bit
    } else {
        flags & !bit
    }
}

// ── The settings in use ──────────────────────────────────────────────────

static HIGH_CONTRAST: AtomicU32 = AtomicU32::new(HIGH_CONTRAST_FLAGS);
static STICKY_KEYS: AtomicU32 = AtomicU32::new(STICKY_KEYS_FLAGS);
static ANIMATION: AtomicBool = AtomicBool::new(true);
static MESSAGE: AtomicU32 = AtomicU32::new(MESSAGE_SECONDS);

#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    /// Each unit test's own (they run side by side).
    static TEST: core::cell::Cell<Settings> = const {
        core::cell::Cell::new(Settings { high_contrast: HIGH_CONTRAST_FLAGS, sticky_keys: STICKY_KEYS_FLAGS, animation: true, message_seconds: MESSAGE_SECONDS })
    };
    /// What this test's changes told programs: the SET actions.
    static TEST_TOLD: core::cell::RefCell<Vec<u32>> = const { core::cell::RefCell::new(Vec::new()) };
}

/// The settings in use.
pub fn current() -> Settings {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST.with(|t| t.get());
    }
    Settings {
        high_contrast: HIGH_CONTRAST.load(Ordering::Relaxed),
        sticky_keys: STICKY_KEYS.load(Ordering::Relaxed),
        animation: ANIMATION.load(Ordering::Relaxed),
        message_seconds: MESSAGE.load(Ordering::Relaxed),
    }
}

/// Use `settings` from now on (nothing kept, nobody told). Returns the
/// SET actions of what changed.
pub fn set(settings: Settings) -> Vec<u32> {
    let changes = settings.changes(&current());
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        TEST.with(|t| t.set(settings));
        return changes;
    }
    HIGH_CONTRAST.store(settings.high_contrast, Ordering::Relaxed);
    STICKY_KEYS.store(settings.sticky_keys, Ordering::Relaxed);
    ANIMATION.store(settings.animation, Ordering::Relaxed);
    MESSAGE.store(settings.message_seconds, Ordering::Relaxed);
    changes
}

/// High contrast is on: the system colours and OTW's palette are its.
pub fn high_contrast() -> bool {
    current().high_contrast_on()
}

/// Animations are wanted (off: reduce motion).
pub fn animation() -> bool {
    current().animation
}

/// Sticky keys are on.
pub fn sticky_keys() -> bool {
    current().sticky_keys_on()
}

// ── Where they are kept ──────────────────────────────────────────────────

fn sz_number(path: &str, value: &str) -> Option<u32> {
    let (_, data) = crate::win32::registry::query(path, value)?;
    core::str::from_utf8(&data).ok()?.trim_end_matches('\0').trim().parse().ok()
}

/// The user's settings as kept under `hkcu` (their key); Windows' own
/// where a value is not there.
pub fn saved(hkcu: &str) -> Settings {
    use crate::win32::registry;
    let d = Settings::default();
    let high_contrast = sz_number(&alloc::format!("{hkcu}\\{HIGH_CONTRAST_KEY}"), "Flags").unwrap_or(d.high_contrast);
    let sticky_keys = sz_number(&alloc::format!("{hkcu}\\{STICKY_KEYS_KEY}"), "Flags").unwrap_or(d.sticky_keys);
    let message_seconds = match registry::query(&alloc::format!("{hkcu}\\{ACCESSIBILITY}"), "MessageDuration") {
        Some((REG_DWORD, data)) if data.len() >= 4 => u32::from_le_bytes([data[0], data[1], data[2], data[3]]),
        _ => d.message_seconds,
    };
    let animation = match registry::query(&alloc::format!("{hkcu}\\{DESKTOP_KEY}"), "UserPreferencesMask") {
        Some((_, mask)) if mask.len() > ANIMATION_BYTE => mask[ANIMATION_BYTE] & ANIMATION_BIT != 0,
        _ => d.animation,
    };
    Settings { high_contrast, sticky_keys, animation, message_seconds }
}

/// Keep `settings` as the user's under `hkcu`, as Windows writes them.
/// `UserPreferencesMask`'s other bits are left as they are (Windows'
/// own when there is none).
pub fn save(hkcu: &str, settings: &Settings) {
    use crate::win32::registry;
    let hc = alloc::format!("{hkcu}\\{HIGH_CONTRAST_KEY}");
    registry::set(&hc, "Flags", REG_SZ, settings.high_contrast.to_string().as_bytes());
    if settings.high_contrast_on() && registry::query(&hc, "High Contrast Scheme").is_none_or(|(_, d)| d.is_empty()) {
        registry::set(&hc, "High Contrast Scheme", REG_SZ, HIGH_CONTRAST_SCHEME.as_bytes());
    }
    registry::set(&alloc::format!("{hkcu}\\{STICKY_KEYS_KEY}"), "Flags", REG_SZ, settings.sticky_keys.to_string().as_bytes());
    registry::set(&alloc::format!("{hkcu}\\{ACCESSIBILITY}"), "MessageDuration", REG_DWORD, &settings.message_seconds.to_le_bytes());
    let desktop = alloc::format!("{hkcu}\\{DESKTOP_KEY}");
    let mut mask = match registry::query(&desktop, "UserPreferencesMask") {
        Some((_, mask)) if mask.len() > ANIMATION_BYTE => mask,
        // Windows 10's (Server 2022's runner has 90 12 03 80 10 00 00 00,
        // the same but for this bit).
        _ => vec![0x90, 0x12, 0x03, 0x80, 0x12, 0x00, 0x00, 0x00],
    };
    if settings.animation {
        mask[ANIMATION_BYTE] |= ANIMATION_BIT;
    } else {
        mask[ANIMATION_BYTE] &= !ANIMATION_BIT;
    }
    registry::set(&desktop, "UserPreferencesMask", REG_BINARY, &mask);
    registry::flush();
}

/// The user's settings, as they kept them (at log-on).
pub fn load(hkcu: &str) {
    set(saved(hkcu));
}

/// Switch to `settings` for the user `hkcu` (the quick settings): kept,
/// in use, and every program told of each change. Returns the SET
/// actions of what changed.
pub fn apply(hkcu: &str, settings: Settings) -> Vec<u32> {
    let changes = set(settings);
    save(hkcu, &settings);
    tell(&changes);
    changes
}

// ── What programs are told ───────────────────────────────────────────────

/// The messages each top-level window gets for a change by `action` (a
/// SET action): WM_SETTINGCHANGE with wParam the action and lParam an
/// empty string; high contrast then WM_SYSCOLORCHANGE, and the word that
/// the look changed ("ImmersiveColorSet", which Windows' theme service
/// sends after it), so frames and programs that follow the theme are
/// drawn again.
pub fn messages_for(action: u32) -> Vec<(u32, u32, Option<&'static str>)> {
    let mut messages = vec![(WM_SETTINGCHANGE, action, Some(crate::win32::user::setting_section(action)))];
    if action == SPI_SETHIGHCONTRAST {
        messages.push((WM_SYSCOLORCHANGE, 0, None));
        messages.push((WM_SETTINGCHANGE, 0, Some(crate::win32::theme::IMMERSIVE_COLOR_SET)));
        // The theme is gone (on) or back (off): WM_THEMECHANGED with wParam
        // 3 or 4 in its low word and lParam 1, after them (theme488b's hc,
        // run 50533952270; its high word, a count, is left 0).
        messages.push((WM_THEMECHANGED, if high_contrast() { HC_THEME_OFF } else { HC_THEME_ON }, None));
    }
    messages
}

/// WM_THEMECHANGED, and its wParam when high contrast turns the theme
/// off, and on again.
pub const WM_THEMECHANGED: u32 = 0x031A;
pub const HC_THEME_OFF: u32 = 3;
pub const HC_THEME_ON: u32 = 4;

/// The cross-process messages telling `targets` (top-level windows, each
/// with its process) of `changes`, as notifications (nobody is waited
/// for); a text lParam is copied into each receiver, Unicode (an ANSI
/// window gets it converted).
pub fn change_messages(changes: &[u32], targets: &[(u32, u32)]) -> Vec<(u32, crate::win32::xmsg::Message)> {
    use crate::win32::xmsg;
    let mut out = Vec::new();
    for &action in changes {
        for (message, wparam, text) in messages_for(action) {
            let data = text.map(|text| {
                let mut units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                units.extend_from_slice(&[0, 0]);
                units
            });
            for &(hwnd, pid) in targets {
                out.push((
                    pid,
                    xmsg::Message {
                        id: 0,
                        high: (0, 0),
                        from: 0,
                        thread: 0,
                        hwnd,
                        message,
                        wparam,
                        // (Any value but 0 with text: the receiver points it
                        // at its copy.)
                        lparam: u32::from(data.is_some() || message == WM_THEMECHANGED),
                        wide: true,
                        kind: xmsg::Kind::Notify,
                        data: data.clone(),
                    },
                ));
            }
        }
    }
    out
}

/// Tell every running program's top-level windows of `changes`.
pub fn tell(changes: &[u32]) {
    if changes.is_empty() {
        return;
    }
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_TOLD.with(|t| t.borrow_mut().extend_from_slice(changes));
    }
    use crate::win32::{kobj, xmsg};
    let targets = kobj::with(|k| k.broadcast_targets(0, false));
    for (pid, message) in change_messages(changes, &targets) {
        xmsg::deliver_to(pid, message);
    }
}

/// A unit test's program told programs of `changes` (SET actions).
#[cfg(any(test, feature = "testing"))]
pub fn note_told(changes: &[u32]) {
    TEST_TOLD.with(|t| t.borrow_mut().extend_from_slice(changes));
}

/// What this unit test's thread told programs (the SET actions), taken.
#[cfg(any(test, feature = "testing"))]
pub fn test_told() -> Vec<u32> {
    TEST_TOLD.with(|t| core::mem::take(&mut *t.borrow_mut()))
}

/// Whether a message from the system says high contrast changed (the
/// frames are drawn again, as for a change of look).
pub fn is_look_change(message: &crate::win32::xmsg::Message) -> bool {
    message.from == 0 && message.message == WM_SETTINGCHANGE && message.wparam == SPI_SETHIGHCONTRAST
}

// ── SystemParametersInfo ─────────────────────────────────────────────────

/// SystemParametersInfo's accessibility actions (`wide`: the W function,
/// whose HIGHCONTRAST has a Unicode scheme name). None for other actions.
///
/// `data` (pvParam) is whole: a 64-bit program's structure may be above
/// 4 GiB (#2084).
pub fn system_parameter(ctx: &ApiContext, memory: &mut dyn GuestMemory, action: u32, data: u64, flags: u32, wide: bool) -> Option<u32> {
    let now = current();
    let ptr = memory.ptr_size();
    // HIGHCONTRAST: cbSize, dwFlags, lpszDefaultScheme (at 8 either way).
    let high_contrast_size = if ptr == 8 { 16 } else { 12 };
    let changed = match action {
        SPI_GETHIGHCONTRAST | SPI_GETSTICKYKEYS => {
            let size = if action == SPI_GETHIGHCONTRAST { high_contrast_size } else { 8 };
            // (uiParam is not looked at; cbSize must be right, or it fails
            // without an error code.)
            if data == 0 || memory.read_u32_at(data) != Some(size) {
                return Some(0);
            }
            if action == SPI_GETSTICKYKEYS {
                let _ = memory.write_u32_at(data + 4, now.sticky_keys);
                return Some(1);
            }
            let _ = memory.write_u32_at(data + 4, now.high_contrast);
            let scheme = scheme_text(ctx, memory, wide);
            let _ = memory.write_ptr_at(data + 8, u64::from(scheme));
            return Some(1);
        }
        SPI_GETCLIENTAREAANIMATION | SPI_GETMESSAGEDURATION => {
            if data == 0 {
                ctx.shared.borrow_mut().last_error = ERROR_NOACCESS;
                return Some(0);
            }
            let answer = if action == SPI_GETCLIENTAREAANIMATION { u32::from(now.animation) } else { now.message_seconds };
            let _ = memory.write_u32_at(data, answer);
            return Some(1);
        }
        SPI_SETHIGHCONTRAST | SPI_SETSTICKYKEYS => {
            let size = if action == SPI_SETHIGHCONTRAST { high_contrast_size } else { 8 };
            if data == 0 || memory.read_u32_at(data) != Some(size) {
                return Some(0);
            }
            let Some(new) = memory.read_u32_at(data + 4) else { return Some(0) };
            if action == SPI_SETHIGHCONTRAST {
                Settings { high_contrast: new, ..now }
            } else {
                Settings { sticky_keys: new, ..now }
            }
        }
        // The value is pvParam itself (Windows took 0 and 100000 alike).
        SPI_SETCLIENTAREAANIMATION => Settings { animation: data != 0, ..now },
        SPI_SETMESSAGEDURATION => Settings { message_seconds: data as u32, ..now },
        _ => return None,
    };
    set(changed);
    if flags & SPIF_UPDATEINIFILE != 0 {
        save("HKEY_CURRENT_USER", &changed);
    }
    // Windows tells even when the value was the same, and only when the
    // change is kept too (spi1226: SPIF_SENDCHANGE alone told nobody).
    if crate::win32::user::spi_tells(flags) {
        crate::win32::user::tell_setting_change(ctx, memory, &[action]);
    }
    Some(1)
}

/// HIGHCONTRAST's scheme name, in the program's memory once (Windows
/// gives its own copy): Windows' scheme, or "" before high contrast was
/// first turned on.
fn scheme_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> u32 {
    let name = if current().high_contrast_on() || scheme_chosen() { HIGH_CONTRAST_SCHEME } else { "" };
    let key = alloc::format!("high contrast scheme {wide} {name}");
    if let Some(&va) = ctx.shared.borrow().wide_strings.get(&key) {
        return va;
    }
    let bytes: Vec<u8> = if wide { name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { name.bytes().chain([0]).collect() };
    let va = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap_or(0);
    if va != 0 {
        let _ = memory.write_bytes(va, &bytes);
        ctx.shared.borrow_mut().wide_strings.insert(key, va);
    }
    va
}

/// The user has had high contrast on before: Windows keeps the scheme's
/// name after it is turned off (measured).
fn scheme_chosen() -> bool {
    crate::win32::registry::query(&alloc::format!("HKEY_CURRENT_USER\\{HIGH_CONTRAST_KEY}"), "High Contrast Scheme").is_some_and(|(_, d)| !d.is_empty())
}

// ── High Contrast Black's system colours ─────────────────────────────────

/// GetSysColor's answers (COLOR_SCROLLBAR..COLOR_MENUBAR) with high
/// contrast on, Windows Server 2022's "High Contrast Black", as Rgb.
pub const HIGH_CONTRAST_COLOURS: [u32; 31] = [
    0x000000, 0x000000, 0x37006E, 0x00002F, 0x000000, 0x000000, 0xFFFFFF, 0xFFFFFF, 0xFFFFFF, 0xFFFFFF, 0xFFFF00, 0x008000, 0x000000, 0x1AEBFF, 0x000000, 0x000000,
    0x808080, 0x3FF23F, 0xFFFFFF, 0xFFFFFF, 0xC0C0C0, 0xFFFFFF, 0xFFFFFF, 0xFFFFFF, 0x000000, 0xC0C0C0, 0xFFFF00, 0x800080, 0x008000, 0x800080, 0x000000,
];

#[cfg(test)]
mod tests;
