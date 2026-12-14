//! The display adapter: the screen modes it offers, the one it shows, and
//! changing it. The host installs its adapter ([`install`]): on bare metal
//! a driver that switches modes at once (QEMU's and Bochs' standard VGA)
//! or the firmware's modes, chosen for the next start; on Linux the
//! desktop window. Programs (`EnumDisplaySettings`,
//! `ChangeDisplaySettings`) and the Settings window see the same modes.
//!
//! After a change made at once the host gives the desktop and every
//! program the new size ([`generation`] says when): programs' maximized
//! windows fill the new screen and every top-level window gets
//! `WM_DISPLAYCHANGE` (`user::display_changed`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};

/// The colour depth programs are told the screen has: 32 bits a pixel,
/// as on Windows since Vista (GetDeviceCaps' BITSPIXEL, a DEVMODE's
/// dmBitsPerPel, WM_DISPLAYCHANGE). Its colour is 24 bits (COLORRES);
/// the fourth byte is the alpha GDI keeps in a compatible bitmap (#268).
pub const BITS: u32 = 32;
/// Every mode's refresh rate.
pub const REFRESH_HZ: u32 = 60;

/// A screen mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
}

impl Mode {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// "1280 x 1024", as the Settings window lists it.
    pub fn label(self) -> String {
        format!("{} \u{d7} {}", self.width, self.height)
    }

    /// Parse "1280x1024" (the saved form).
    pub fn parse(text: &str) -> Option<Self> {
        let (w, h) = text.trim().split_once(['x', 'X'])?;
        let (width, height) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
        (width > 0 && height > 0).then_some(Self { width, height })
    }

    /// The saved form, "1280x1024".
    pub fn text(self) -> String {
        format!("{}x{}", self.width, self.height)
    }
}

/// Sizes adapters offer from, smallest first (those the hardware can show
/// and that fit its memory).
pub const STANDARD: &[Mode] = &[
    Mode::new(640, 480),
    Mode::new(800, 600),
    Mode::new(1024, 768),
    Mode::new(1152, 864),
    Mode::new(1280, 720),
    Mode::new(1280, 800),
    Mode::new(1280, 960),
    Mode::new(1280, 1024),
    Mode::new(1360, 768),
    Mode::new(1366, 768),
    Mode::new(1440, 900),
    Mode::new(1600, 900),
    Mode::new(1600, 1200),
    Mode::new(1680, 1050),
    Mode::new(1920, 1080),
    Mode::new(1920, 1200),
];

/// When a new mode takes effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// At once.
    Now,
    /// When the computer next starts.
    NextStart,
}

/// What a host's display adapter does.
pub trait Adapter: Send {
    /// The adapter's name, for the Settings window ("QEMU standard VGA").
    fn name(&self) -> String;
    /// The modes it can show, smallest first.
    fn modes(&self) -> Vec<Mode>;
    /// The mode on the screen.
    fn current(&self) -> Mode;
    /// When a change takes effect.
    fn takes(&self) -> Takes;
    /// Show `mode` (one of `modes`) now, for a `Takes::Now` adapter.
    fn switch(&mut self, mode: Mode) -> Result<(), String>;
    /// The mode the next start shows (`None`: the adapter's own choice).
    fn saved(&self) -> Option<Mode>;
    /// Keep `mode` for the next start (`None`: back to the adapter's own).
    fn save(&mut self, mode: Option<Mode>) -> Result<(), String>;
}

/// The host's adapter, and what changes to it are remembered.
struct Slot {
    adapter: Option<Box<dyn Adapter>>,
    /// The mode the screen had when the adapter was installed (the
    /// start's): the registry's mode while nothing is kept.
    boot: Option<Mode>,
    /// The process whose change, not kept, is on the screen: when it ends,
    /// the registry's mode comes back (as Windows does).
    owner: Option<u32>,
}

impl Slot {
    const fn new() -> Self {
        Self { adapter: None, boot: None, owner: None }
    }
}

static ADAPTER: Mutex<Slot> = Mutex::new(Slot::new());
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    // Each unit test's thread its own adapter (they run side by side).
    static TEST_ADAPTER: std::cell::RefCell<Slot> = const { std::cell::RefCell::new(Slot::new()) };
}
/// Changes made at once so far.
static GENERATION: AtomicU64 = AtomicU64::new(0);
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    static TEST_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn with_slot<R>(f: impl FnOnce(&mut Slot) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_ADAPTER.with(|slot| f(&mut slot.borrow_mut()));
    }
    f(&mut ADAPTER.lock().unwrap())
}

fn with<R>(f: impl FnOnce(&mut Option<Box<dyn Adapter>>) -> R) -> R {
    with_slot(|slot| f(&mut slot.adapter))
}

fn bump() {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_GENERATION.with(|g| g.set(g.get() + 1));
    }
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// How many changes were made at once so far: the host follows when it
/// grows.
pub fn generation() -> u64 {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_GENERATION.with(|g| g.get());
    }
    GENERATION.load(Ordering::SeqCst)
}

/// The host's adapter, from now on.
pub fn install(adapter: Box<dyn Adapter>) {
    with_slot(|slot| {
        slot.boot = Some(adapter.current());
        slot.owner = None;
        slot.adapter = Some(adapter);
    });
}

/// Whether a host installed an adapter.
pub fn installed() -> bool {
    with(|slot| slot.is_some())
}

/// The adapter's name, if there is one.
pub fn name() -> Option<String> {
    with(|slot| slot.as_ref().map(|a| a.name()))
}

/// The modes on offer; without an adapter, only `screen` (the size the
/// desktop has).
pub fn modes(screen: (i32, i32)) -> Vec<Mode> {
    with(|slot| slot.as_ref().map(|a| a.modes())).unwrap_or_else(|| vec![Mode::new(screen.0 as u32, screen.1 as u32)])
}

/// The mode on the screen; without an adapter, `screen`.
pub fn current(screen: (i32, i32)) -> Mode {
    with(|slot| slot.as_ref().map(|a| a.current())).unwrap_or(Mode::new(screen.0 as u32, screen.1 as u32))
}

/// When changes take effect (at once without an adapter: nothing changes).
pub fn takes() -> Takes {
    with(|slot| slot.as_ref().map(|a| a.takes())).unwrap_or(Takes::Now)
}

/// The mode saved for the next start, if any.
pub fn saved() -> Option<Mode> {
    with(|slot| slot.as_ref().and_then(|a| a.saved()))
}

/// What asking for a mode did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changed {
    /// The screen shows it now.
    Now,
    /// It is kept for the next start.
    NextStart,
    /// The screen shows it already.
    Same,
    /// The adapter has no such mode.
    BadMode,
    /// The adapter could not.
    Failed(String),
}

/// Show `mode`: at once on an adapter that can (then also keep it for the
/// next start when `keep`), else keep it for the next start.
pub fn change(mode: Mode, keep: bool) -> Changed {
    let result = with(|slot| {
        let Some(adapter) = slot.as_mut() else {
            return Changed::Failed("There is no display adapter to change.".into());
        };
        if !adapter.modes().contains(&mode) {
            return Changed::BadMode;
        }
        match adapter.takes() {
            Takes::Now => {
                if keep {
                    if let Err(why) = adapter.save(Some(mode)) {
                        return Changed::Failed(why);
                    }
                }
                if mode == adapter.current() {
                    return Changed::Same;
                }
                match adapter.switch(mode) {
                    Ok(()) => Changed::Now,
                    Err(why) => Changed::Failed(why),
                }
            }
            Takes::NextStart => {
                // The mode asked for is kept, even the one on the screen:
                // that may itself be the one kept (the firmware's own
                // choice may differ).
                let shown = if mode == adapter.current() { Changed::Same } else { Changed::NextStart };
                if adapter.saved() == Some(mode) {
                    return shown;
                }
                match adapter.save(Some(mode)) {
                    Ok(()) => shown,
                    Err(why) => Changed::Failed(why),
                }
            }
        }
    });
    if result == Changed::Now {
        bump();
    }
    if keep && matches!(result, Changed::Now | Changed::Same | Changed::NextStart) {
        with_slot(|slot| slot.owner = None);
    }
    result
}

/// The registry's mode: the one kept for the next start, else the one the
/// screen had at the start.
pub fn registry() -> Option<Mode> {
    saved().or_else(|| with_slot(|slot| slot.boot))
}

/// A program (`pid`) showed `mode` without keeping it: at once, and until
/// it ends ([`process_ended`]) or another mode is kept.
pub fn change_for(pid: u32, mode: Mode, keep: bool) -> Changed {
    let result = change(mode, keep);
    if !keep && matches!(result, Changed::Now | Changed::Same) {
        let back_to_registry = Some(mode) == registry();
        with_slot(|slot| slot.owner = if back_to_registry { None } else { Some(pid) });
    }
    result
}

/// Process `pid` ended: if the screen shows a mode it asked for and did
/// not keep, the registry's mode comes back.
pub fn process_ended(pid: u32) {
    let owned = with_slot(|slot| {
        let owned = slot.owner == Some(pid);
        if owned {
            slot.owner = None;
        }
        owned
    });
    if let Some(mode) = owned.then(registry).flatten() {
        let _ = change(mode, false);
    }
}

/// An adapter in memory, for tests and for hosts that apply changes
/// themselves: `switch` records the mode; the host shows it.
pub struct Memory {
    pub name: String,
    pub modes: Vec<Mode>,
    pub current: Mode,
    pub takes: Takes,
    pub saved: Option<Mode>,
}

impl Adapter for Memory {
    fn name(&self) -> String {
        self.name.clone()
    }
    fn modes(&self) -> Vec<Mode> {
        self.modes.clone()
    }
    fn current(&self) -> Mode {
        self.current
    }
    fn takes(&self) -> Takes {
        self.takes
    }
    fn switch(&mut self, mode: Mode) -> Result<(), String> {
        self.current = mode;
        Ok(())
    }
    fn saved(&self) -> Option<Mode> {
        self.saved
    }
    fn save(&mut self, mode: Option<Mode>) -> Result<(), String> {
        self.saved = mode;
        Ok(())
    }
}

/// The standard sizes up to `max` that fit in `memory` bytes at 32 bits a
/// pixel (and `extra`, the size the screen has now, if it is not one).
pub fn fitting(max: Mode, memory: u64, extra: Option<Mode>) -> Vec<Mode> {
    let mut modes: Vec<Mode> = STANDARD
        .iter()
        .copied()
        .filter(|m| m.width <= max.width && m.height <= max.height && m.width as u64 * m.height as u64 * 4 <= memory)
        .collect();
    if let Some(extra) = extra {
        if !modes.contains(&extra) {
            modes.push(extra);
        }
    }
    modes.sort_by_key(|m| (m.width as u64 * m.height as u64, m.width));
    modes
}

/// The mode to switch to at start. The one kept for the next start wins
/// when the card can show it and it is not already showing. When the
/// firmware left the screen off (`current` is 0x0), the largest mode.
pub fn opening_mode(current: Mode, modes: &[Mode], saved: Option<Mode>) -> Option<Mode> {
    if let Some(saved) = saved.filter(|mode| *mode != current && modes.contains(mode)) {
        return Some(saved);
    }
    if current.width == 0 || current.height == 0 {
        return modes.iter().rev().copied().find(|mode| mode.width > 0 && mode.height > 0);
    }
    None
}

/// The smallest scanline stride in pixels (>= `mode.width`) whose 32-bit
/// framebuffer (`stride * 4 * mode.height` bytes) is a multiple of 16 KiB
/// (Apple Silicon's host page size: QEMU's `bochs-display` under HVF
/// asserts that the dirty-tracked framebuffer size is page-aligned). Falls
/// back to `mode.width` if padding would exceed `memory`.
pub fn aligned_stride(mode: Mode, memory: u64) -> u32 {
    const PIXELS_PER_16K: u32 = 16 * 1024 / 4;
    let mut a = mode.height;
    let mut b = PIXELS_PER_16K;
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    let step = PIXELS_PER_16K / a.max(1);
    let stride = mode.width.div_ceil(step) * step;
    if stride as u64 * mode.height as u64 * 4 <= memory {
        stride
    } else {
        mode.width
    }
}

#[cfg(any(test, feature = "testing"))]
#[allow(unused_imports, dead_code)]
pub mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// An adapter with three modes on this test's thread.
    pub fn install_memory(takes: Takes, current: Mode) {
        install(Box::new(Memory {
            name: "Test adapter".into(),
            modes: vec![Mode::new(800, 600), Mode::new(1024, 768), Mode::new(1280, 1024)],
            current,
            takes,
            saved: None,
        }));
    }

    #[test]
    fn modes_parse_and_print() {
        assert_eq!(Mode::parse(" 1280x1024 "), Some(Mode::new(1280, 1024)));
        assert_eq!(Mode::parse("1280 X 720"), Some(Mode::new(1280, 720)));
        assert_eq!(Mode::parse("0x5"), None);
        assert_eq!(Mode::parse("wide"), None);
        assert_eq!(Mode::new(800, 600).text(), "800x600");
    }

    #[test]
    fn without_an_adapter_the_screen_is_the_only_mode() {
        with(|slot| *slot = None);
        assert_eq!(modes((1024, 700)), vec![Mode::new(1024, 700)]);
        assert_eq!(current((1024, 700)), Mode::new(1024, 700));
        assert!(matches!(change(Mode::new(800, 600), false), Changed::Failed(_)));
    }

    #[test]
    fn a_live_adapter_switches_at_once_and_counts_the_change() {
        install_memory(Takes::Now, Mode::new(1024, 768));
        let before = generation();
        assert_eq!(change(Mode::new(640, 480), false), Changed::BadMode);
        assert_eq!(change(Mode::new(1024, 768), false), Changed::Same);
        assert_eq!(generation(), before);
        assert_eq!(change(Mode::new(1280, 1024), false), Changed::Now);
        assert_eq!(current((0, 0)), Mode::new(1280, 1024));
        assert_eq!(generation(), before + 1);
        assert_eq!(saved(), None, "not kept unless asked");
        assert_eq!(change(Mode::new(800, 600), true), Changed::Now);
        assert_eq!(saved(), Some(Mode::new(800, 600)));
    }

    #[test]
    fn a_firmware_adapter_keeps_the_choice_for_the_next_start() {
        install_memory(Takes::NextStart, Mode::new(1024, 768));
        let before = generation();
        assert_eq!(change(Mode::new(1280, 1024), false), Changed::NextStart);
        assert_eq!(saved(), Some(Mode::new(1280, 1024)));
        assert_eq!(current((0, 0)), Mode::new(1024, 768), "the screen stays as it is");
        assert_eq!(generation(), before);
        // Choosing the mode on the screen again keeps that one.
        assert_eq!(change(Mode::new(1024, 768), false), Changed::Same);
        assert_eq!(saved(), Some(Mode::new(1024, 768)));
    }

    #[test]
    fn the_mode_a_start_took_from_the_kept_choice_stays_kept() {
        // The firmware showed the kept 1280x1024 at this start.
        install(Box::new(Memory { name: "Test".into(), modes: vec![Mode::new(1024, 768), Mode::new(1280, 1024)], current: Mode::new(1280, 1024), takes: Takes::NextStart, saved: Some(Mode::new(1280, 1024)) }));
        assert_eq!(change(Mode::new(1280, 1024), false), Changed::Same);
        assert_eq!(saved(), Some(Mode::new(1280, 1024)), "not forgotten");
    }

    #[test]
    fn a_programs_change_ends_with_it() {
        install_memory(Takes::Now, Mode::new(1024, 768));
        assert_eq!(registry(), Some(Mode::new(1024, 768)), "the start's mode");
        assert_eq!(change_for(7, Mode::new(800, 600), false), Changed::Now);
        // Another process ending changes nothing.
        process_ended(8);
        assert_eq!(current((0, 0)), Mode::new(800, 600));
        process_ended(7);
        assert_eq!(current((0, 0)), Mode::new(1024, 768));
        // Kept: it stays after the program.
        assert_eq!(change_for(7, Mode::new(1280, 1024), true), Changed::Now);
        process_ended(7);
        assert_eq!(current((0, 0)), Mode::new(1280, 1024));
        assert_eq!(registry(), Some(Mode::new(1280, 1024)));
        // A change kept elsewhere (Settings) frees the screen from a
        // program's change.
        change_for(9, Mode::new(800, 600), false);
        change(Mode::new(800, 600), true);
        change(Mode::new(1024, 768), false);
        process_ended(9);
        assert_eq!(current((0, 0)), Mode::new(1024, 768));
    }

    #[test]
    fn fitting_modes_are_those_the_memory_holds() {
        let modes = fitting(Mode::new(1920, 1080), 1024 * 768 * 4, Some(Mode::new(1000, 700)));
        assert_eq!(modes.last(), Some(&Mode::new(1024, 768)));
        assert!(modes.contains(&Mode::new(1000, 700)));
        assert!(modes.windows(2).all(|w| w[0].width as u64 * w[0].height as u64 <= w[1].width as u64 * w[1].height as u64));
        assert!(!fitting(Mode::new(1280, 1024), u64::MAX, None).contains(&Mode::new(1366, 768)));
    }

    #[test]
    fn a_display_the_firmware_left_off_opens_at_its_largest_mode() {
        let modes = fitting(Mode::new(1920, 1200), u64::MAX, None);
        assert_eq!(opening_mode(Mode::new(0, 0), &modes, None), Some(Mode::new(1920, 1200)));
        // A mode kept for the next start still wins, and one already
        // showing is left as it is.
        assert_eq!(opening_mode(Mode::new(0, 0), &modes, Some(Mode::new(1280, 720))), Some(Mode::new(1280, 720)));
        assert_eq!(opening_mode(Mode::new(1024, 768), &modes, None), None);
        assert_eq!(opening_mode(Mode::new(1024, 768), &modes, Some(Mode::new(1024, 768))), None);
        assert_eq!(opening_mode(Mode::new(1024, 768), &modes, Some(Mode::new(640, 480))), Some(Mode::new(640, 480)));
    }

    #[test]
    fn aligned_stride_keeps_every_standard_mode_16k_aligned() {
        let vgamem = 16 * 1024 * 1024;
        for &mode in STANDARD {
            let stride = aligned_stride(mode, vgamem);
            assert!(stride >= mode.width);
            let bytes = stride as u64 * mode.height as u64 * 4;
            assert_eq!(bytes % (16 * 1024), 0, "{mode:?} -> stride {stride} ({bytes} bytes)");
            assert!(bytes <= vgamem, "{mode:?} -> stride {stride} exceeds 16 MiB");
        }
        assert_eq!(aligned_stride(Mode::new(1920, 1200), vgamem), 2048);
        assert_eq!(aligned_stride(Mode::new(1024, 768), vgamem), 1024);
    }
}
