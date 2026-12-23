//! The screen's scale (#23): the system DPI, chosen from the panel's size
//! or by the user, and each process's DPI awareness, which decides what it
//! is told.
//!
//! **The scale.** OTW offers Windows' steps 100, 125, 150, 175 and 200 %
//! (96, 120, 144, 168 and 192 DPI). Without a choice it takes the one the
//! panel's size recommends ([`recommended`]): the largest step whose DPI
//! the panel's own (pixels over its size in the firmware's EDID) reaches,
//! so a logical inch is never larger on the screen than a real one (a
//! 15.6" 1920 x 1080 panel, 142 DPI: 125 %; 14", 158 DPI: 150 %; a 24"
//! monitor of 1920 x 1080, 92 DPI: 100 %), and no larger than the screen
//! can hold ([`offered`]: at least 1024 x 600 logical pixels left, so 1920
//! x 1080 offers up to 175 % and 1366 x 768 up to 125 %, as Windows'
//! Settings lists them). Microsoft documents its recommendation only
//! loosely (by the panel's DPI and viewing distance); this rule is OTW's.
//! A screen whose size is not known (QEMU, a projector) is 100 %.
//!
//! The kernel gives the recommendation at boot ([`set_recommended`], from
//! the EDID the firmware read, or `\EFI\OTW\SCALE.TXT` overriding it). The
//! user's choice is Windows' own, `LogPixels` under `HKCU\Control
//! Panel\Desktop` (Settings, Display); the shell sets the session's system
//! DPI from it at log-on ([`set_system_dpi`]), as Windows applies a new
//! system DPI only when the user next signs in.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(test)]
#[path = "dpi_tests.rs"]
mod tests;

/// The DPI of 100 %.
pub const BASE_DPI: u32 = 96;
/// The scales offered, in per cent.
pub const SCALES: [u32; 5] = [100, 125, 150, 175, 200];
/// The least logical screen a scale must leave (`offered`).
const LEAST_SCREEN: (u32, u32) = (1024, 600);

/// The DPI of a scale in per cent (125: 120).
pub const fn dpi_of(percent: u32) -> u32 {
    percent * BASE_DPI / 100
}

/// The scale in per cent of a DPI, to the nearest (144: 150).
pub fn percent_of(dpi: u32) -> u32 {
    (dpi * 100 + BASE_DPI / 2) / BASE_DPI
}

/// `value` at 96 DPI, at `dpi`: MulDiv(value, dpi, 96), a half away from
/// 0, as Windows scales its metrics (17 at 144: 26; -12: -18).
pub fn scale(value: i32, dpi: u32) -> i32 {
    let product = i64::from(value) * i64::from(dpi);
    let half = i64::from(BASE_DPI / 2);
    let scaled = if product >= 0 { (product + half) / i64::from(BASE_DPI) } else { (product - half) / i64::from(BASE_DPI) };
    scaled as i32
}

/// `value` at `dpi`, back at 96 DPI (the other way round from `scale`).
pub fn unscale(value: i32, dpi: u32) -> i32 {
    if dpi == 0 {
        return value;
    }
    let product = i64::from(value) * i64::from(BASE_DPI);
    let half = i64::from(dpi / 2);
    let back = if product >= 0 { (product + half) / i64::from(dpi) } else { (product - half) / i64::from(dpi) };
    back as i32
}

// ── The panel ────────────────────────────────────────────────────────────

const EDID_HEADER: [u8; 8] = [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0];

/// The image's size in millimetres an EDID (1.3 or 1.4, its first 128
/// bytes) gives: its first detailed timing's (bytes 66 to 68), else the
/// basic size in centimetres (bytes 21 and 22). None for a block that is
/// not an EDID (header or checksum wrong) or says no size (a projector),
/// and for a detailed size that is far from the basic one (some panels
/// put their aspect ratio there).
pub fn edid_size_mm(edid: &[u8]) -> Option<(u32, u32)> {
    let block = edid.get(..128)?;
    if block[..8] != EDID_HEADER || block.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)) != 0 {
        return None;
    }
    let basic = (u32::from(block[21]) * 10, u32::from(block[22]) * 10);
    let basic = (basic.0 > 0 && basic.1 > 0).then_some(basic);
    let detailed = (block[54] != 0 || block[55] != 0).then(|| {
        (u32::from(block[66]) | (u32::from(block[68] >> 4) << 8), u32::from(block[67]) | (u32::from(block[68] & 0xF) << 8))
    });
    let near = |(w, h): (u32, u32), (bw, bh): (u32, u32)| w * 2 >= bw && w <= bw * 2 && h * 2 >= bh && h <= bh * 2;
    match (detailed.filter(|&(w, h)| w > 0 && h > 0), basic) {
        (Some(d), Some(b)) if near(d, b) => Some(d),
        (Some(d), None) if d.0 >= 50 && d.1 >= 50 => Some(d),
        (_, b) => b,
    }
}

/// A panel's DPI: `pixels` over `mm`, the mean of across and down, to the
/// nearest.
pub fn panel_dpi(pixels: (u32, u32), mm: (u32, u32)) -> u32 {
    if mm.0 == 0 || mm.1 == 0 {
        return BASE_DPI;
    }
    let across = u64::from(pixels.0) * 254 * 10 / u64::from(mm.0);
    let down = u64::from(pixels.1) * 254 * 10 / u64::from(mm.1);
    ((across + down + 100) / 200) as u32
}

/// The scales a screen of `pixels` offers: those leaving at least 1024 x
/// 600 logical pixels (100 % always).
pub fn offered(pixels: (u32, u32)) -> Vec<u32> {
    SCALES
        .iter()
        .copied()
        .filter(|&s| s == 100 || (pixels.0 * 100 / s >= LEAST_SCREEN.0 && pixels.1 * 100 / s >= LEAST_SCREEN.1))
        .collect()
}

/// The scale a screen of `pixels` whose image is `mm` recommends (above);
/// 100 % when its size is not known.
pub fn recommended(pixels: (u32, u32), mm: Option<(u32, u32)>) -> u32 {
    let Some(mm) = mm else { return 100 };
    let dpi = panel_dpi(pixels, mm);
    let most = offered(pixels).last().copied().unwrap_or(100);
    SCALES.iter().rev().copied().find(|&s| s <= most && dpi >= dpi_of(s)).unwrap_or(100)
}

/// A scale as `\EFI\OTW\SCALE.TXT` (or a test) gives it: "125" or "125%",
/// one of `SCALES`.
pub fn parse_scale(text: &str) -> Option<u32> {
    let number: u32 = text.trim().trim_end_matches('%').trim().parse().ok()?;
    SCALES.contains(&number).then_some(number)
}

/// The most a `LogPixels` value may say (300 %; Windows' custom scaling
/// goes to 500 %, OTW's Settings to 200 %).
pub const MOST_DPI: u32 = 288;

/// The DPI a `LogPixels` value chooses: 96 (100 %) to `MOST_DPI`, else
/// none.
pub fn chosen_dpi(log_pixels: Option<u32>) -> Option<u32> {
    log_pixels.filter(|dpi| (BASE_DPI..=MOST_DPI).contains(dpi))
}

// ── The session ──────────────────────────────────────────────────────────

/// The recommended scale (per cent) and the session's system DPI.
static RECOMMENDED: AtomicU32 = AtomicU32::new(100);
static SYSTEM_DPI: AtomicU32 = AtomicU32::new(BASE_DPI);
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    // Each unit test's thread its own (they run side by side).
    static TEST_STATE: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((100, BASE_DPI)) };
}

/// The scale the screen recommends, in per cent (the kernel's, at boot).
pub fn recommended_scale() -> u32 {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_STATE.with(|s| s.get().0);
    }
    RECOMMENDED.load(Ordering::SeqCst)
}

/// The kernel's recommendation (`recommended`, or SCALE.TXT's).
pub fn set_recommended(percent: u32) {
    let percent = if SCALES.contains(&percent) { percent } else { 100 };
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_STATE.with(|s| s.set((percent, s.get().1)));
    }
    RECOMMENDED.store(percent, Ordering::SeqCst);
}

/// The session's system DPI: what DPI aware programs are told.
pub fn system_dpi() -> u32 {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_STATE.with(|s| s.get().1);
    }
    SYSTEM_DPI.load(Ordering::SeqCst)
}

/// The session's system DPI from now on (the shell's, at log-on).
pub fn set_system_dpi(dpi: u32) {
    let dpi = dpi.clamp(BASE_DPI, MOST_DPI);
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_STATE.with(|s| s.set((s.get().0, dpi)));
    }
    SYSTEM_DPI.store(dpi, Ordering::SeqCst);
}

/// The DPI of a user whose `LogPixels` is `log_pixels`: theirs, else the
/// recommended scale's.
pub fn user_dpi(log_pixels: Option<u32>) -> u32 {
    chosen_dpi(log_pixels).unwrap_or_else(|| dpi_of(recommended_scale()))
}

