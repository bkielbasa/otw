//! The system caret as the desktop shows it (#630).
//!
//! USER32 keeps the caret's state (`GuiState::caret`: CreateCaret,
//! SetCaretPos, ShowCaret/HideCaret, DestroyCaret); this draws it. As on
//! Windows it is an XOR of its rectangle (or of CreateCaret's bitmap, or
//! a grey one for `(HBITMAP)1`) over what the window shows, at its place
//! in its window's client area, blinking every GetCaretBlinkTime
//! milliseconds while it shows: on for one period from the moment it was
//! last created, moved or shown, off for the next.
//!
//! OTW draws it over the composed frame rather than into the window's
//! surface: what the program reads back of its window (BitBlt from its
//! DC, PrintWindow) never has the caret in it, a program drawing over
//! the caret without hiding it leaves no XOR trail, and blinking redraws
//! no surface. Windows' own rule that the caret is hidden while its
//! window paints (BeginPaint to EndPaint) is kept in `user`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Arc;

use crate::win32::gfx::{Rect, Region, Rgb, Surface};
use crate::win32::GuiState;

/// GetCaretBlinkTime's answer until SetCaretBlinkTime: Windows' default.
pub const BLINK_MS: u32 = 530;

/// SetCaretBlinkTime(INFINITE): the caret does not blink.
pub const NO_BLINK: u32 = u32::MAX;

/// What CreateCaret's bitmap argument made the caret.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// NULL: a solid block, every pixel inverted.
    #[default]
    Solid,
    /// `(HBITMAP)1`: grey (each pixel XORed with 0x808080).
    Grey,
    /// A bitmap's pixels, XORed with what is under them (white inverts,
    /// black leaves alone), top row first.
    Bitmap { width: i32, height: i32, pixels: Arc<Vec<Rgb>> },
}

impl Look {
    /// What pixel `(x, y)` of the caret is XORed with.
    fn mask(&self, x: i32, y: i32) -> Rgb {
        match self {
            Look::Solid => 0xFF_FFFF,
            Look::Grey => 0x80_8080,
            Look::Bitmap { width, pixels, .. } => pixels.get((y * width + x) as usize).copied().unwrap_or(0) & 0xFF_FFFF,
        }
    }
}

/// The user's caret blink time (#647): `CursorBlinkRate` under the
/// user's `Control Panel\Desktop` (`hkcu`), where Windows keeps it (a
/// REG_SZ of milliseconds; "-1" for no blink). Windows' 530 ms without
/// one, or one it cannot read.
pub fn user_blink_ms(hkcu: &str) -> u32 {
    let data = crate::win32::registry::query(&format!("{hkcu}\\Control Panel\\Desktop"), "CursorBlinkRate").map(|(_, data)| data);
    blink_of(data.as_deref())
}

/// SetCaretBlinkTime's blink (#655): on Windows it is system-wide, every
/// program's caret and the shell's, until log-off (it is not saved: the
/// next log-on starts from the user's `CursorBlinkRate` again). NONE: no
/// program set one this session.
static SESSION_BLINK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(NONE);
const NONE: u64 = u64::MAX;
// Unit tests run side by side: each thread its own session's.
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    static TEST_SESSION_BLINK: std::cell::Cell<u64> = const { std::cell::Cell::new(NONE) };
}

fn session_cell(set: Option<u64>) -> u64 {
    use std::sync::atomic::Ordering;
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SESSION_BLINK.with(|c| match set {
            Some(v) => c.replace(v),
            None => c.get(),
        });
    }
    match set {
        Some(v) => SESSION_BLINK.swap(v, Ordering::AcqRel),
        None => SESSION_BLINK.load(Ordering::Acquire),
    }
}

/// The blink SetCaretBlinkTime set this session, if one did.
pub fn session_blink() -> Option<u32> {
    let v = session_cell(None);
    (v != NONE).then_some(v as u32)
}

/// SetCaretBlinkTime(`ms`): every caret blinks so from now on, until
/// log-off.
pub fn set_session_blink(ms: u32) {
    session_cell(Some(u64::from(ms)));
}

/// Someone logged on or off: the next carets blink at the user's
/// `CursorBlinkRate` again.
pub fn session_changed() {
    session_cell(Some(NONE));
}

/// GetCaretBlinkTime of a program or the shell run by the user whose
/// HKEY_CURRENT_USER is `hkcu`: what SetCaretBlinkTime set this session,
/// else the user's `CursorBlinkRate` ([`user_blink_ms`]).
pub fn blink_ms(hkcu: &str) -> u32 {
    session_blink().unwrap_or_else(|| user_blink_ms(hkcu))
}

/// [`user_blink_ms`] of the value's data.
pub fn blink_of(data: Option<&[u8]>) -> u32 {
    let Some(data) = data else { return BLINK_MS };
    // (ANSI or UTF-16: the digits are the bytes that are not 0.)
    let text: String = data.iter().filter(|&&b| b != 0).map(|&b| b as char).collect();
    match text.trim().parse::<i64>() {
        Ok(-1) => NO_BLINK,
        Ok(ms) if ms > 0 && ms <= i64::from(u32::MAX - 1) => ms as u32,
        _ => BLINK_MS,
    }
}

/// Whether a caret that began its blink at `since_us` is on at `now_us`
/// (`blink_ms` on, as long off), and when that next changes (None: it
/// does not blink).
pub fn phase(since_us: u64, now_us: u64, blink_ms: u32) -> (bool, Option<u64>) {
    if blink_ms == NO_BLINK || blink_ms == 0 {
        return (true, None);
    }
    let period = u64::from(blink_ms) * 1000;
    let elapsed = now_us.saturating_sub(since_us);
    let on = (elapsed / period) % 2 == 0;
    (on, Some(since_us + (elapsed / period + 1) * period))
}

/// Now, on the clock the caret's blink is timed by (microseconds).
pub fn now_us() -> u64 {
    crate::win32::procs::now()
}

/// The caret as a frame shows it: where on its top-level window's surface,
/// where it may show (its window's visible client area), and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shot {
    pub rect: Rect,
    pub clip: Region,
    pub look: Look,
}

impl Shot {
    /// XOR it onto `frame`, where its top-level window's surface is at
    /// `(ox, oy)`.
    pub fn draw_on(&self, frame: &mut Surface, ox: i32, oy: i32) {
        self.draw_within(frame, ox, oy, &Region::from_rect(frame.bounds()));
    }

    /// Where it shows on a frame its top-level window's surface is at
    /// `(ox, oy)` of.
    pub fn area(&self, ox: i32, oy: i32) -> Region {
        let mut area = self.clip.intersect_rect(&self.rect);
        area.offset(ox, oy);
        area
    }

    /// [`draw_on`](Self::draw_on) only inside `within` of `frame` (none of
    /// its rectangles over another): the pixels composed anew. One left as
    /// it was has the caret already, and a second XOR would take it off.
    pub fn draw_within(&self, frame: &mut Surface, ox: i32, oy: i32, within: &Region) {
        let clip = self.area(ox, oy).intersect(within).intersect_rect(&frame.bounds());
        let (x0, y0) = (self.rect.left + ox, self.rect.top + oy);
        for r in &clip.rects {
            for y in r.top..r.bottom {
                let row = (y * frame.width) as usize;
                for x in r.left..r.right {
                    frame.pixels[row + x as usize] ^= self.look.mask(x - x0, y - y0);
                }
            }
        }
    }
}

/// The caret in top-level window `top` at `now_us`: drawn (Some, in its
/// on phase) or not, and when that changes next (None: it shows nowhere
/// in `top`, or does not blink).
pub fn shoot(gui: &GuiState, top: u32, now_us: u64) -> (Option<Shot>, Option<u64>) {
    let (hwnd, x, y, width, height, shown) = gui.caret;
    if hwnd == 0 || !shown {
        return (None, None);
    }
    let Some((owner_top, ox, oy, clip)) = crate::win32::user::dc_geometry(gui, hwnd, true) else {
        return (None, None);
    };
    if owner_top != top || clip.is_empty() {
        return (None, None);
    }
    let (on, next) = phase(gui.caret_since, now_us, session_blink().unwrap_or(gui.caret_blink));
    let shot = on.then(|| Shot { rect: Rect::sized(ox + x, oy + y, width, height), clip, look: gui.caret_look.clone() });
    (shot, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_on_for_a_period_then_off_for_one() {
        assert_eq!(phase(1_000, 1_000, 530), (true, Some(531_000)));
        assert_eq!(phase(1_000, 530_999, 530), (true, Some(531_000)));
        assert_eq!(phase(1_000, 531_000, 530), (false, Some(1_061_000)));
        assert_eq!(phase(1_000, 1_061_000, 530), (true, Some(1_591_000)));
        assert_eq!(phase(1_000, 5_000, NO_BLINK), (true, None), "INFINITE: always on");
    }

    #[test]
    fn the_users_blink_rate_is_read_as_windows_keeps_it() {
        assert_eq!(blink_of(None), BLINK_MS);
        assert_eq!(blink_of(Some(b"300\0")), 300);
        assert_eq!(blink_of(Some(b"1200")), 1200);
        assert_eq!(blink_of(Some(b"-1\0")), NO_BLINK, "-1: it does not blink");
        assert_eq!(blink_of(Some(&[b'2', 0, b'5', 0, b'0', 0, 0, 0])), 250, "UTF-16");
        assert_eq!(blink_of(Some(b"x")), BLINK_MS);
        assert_eq!(blink_of(Some(b"0")), BLINK_MS);
    }

    #[test]
    fn its_pixels_are_xored_inside_its_window_only() {
        let mut frame = Surface::new(20, 10, 24);
        frame.pixels.fill(0xFF_FFFF);
        frame.pixels[3] = 0x12_3456;
        let shot = Shot { rect: Rect::sized(2, 0, 2, 4), clip: Region::from_rect(Rect::new(0, 0, 20, 3)), look: Look::Solid };
        // The window's surface at (1, 1) of the frame.
        shot.draw_on(&mut frame, 1, 1);
        let at = |f: &Surface, x: i32, y: i32| f.pixels[(y * f.width + x) as usize];
        assert_eq!(at(&frame, 3, 1), 0, "white inverted");
        assert_eq!(at(&frame, 4, 3), 0);
        assert_eq!(at(&frame, 3, 4), 0xFF_FFFF, "below its window's visible area");
        assert_eq!(at(&frame, 5, 1), 0xFF_FFFF, "right of it");
        // Twice: gone.
        shot.draw_on(&mut frame, 1, 1);
        assert!(frame.pixels.iter().enumerate().all(|(i, &p)| p == if i == 3 { 0x12_3456 } else { 0xFF_FFFF }));
        let grey = Shot { look: Look::Grey, ..shot };
        grey.draw_on(&mut frame, 1, 1);
        assert_eq!(at(&frame, 3, 1), 0x7F_7F7F);
    }
}
