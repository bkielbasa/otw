//! What a notch of the mouse wheel scrolls (#1539): SPI_GETWHEELSCROLLLINES
//! lines for each WHEEL_DELTA (120), a page for WHEEL_PAGESCROLL, nothing
//! for 0, never more than a page a notch; a smaller delta (a touchpad's)
//! is kept per window until it makes a line, and dropped when the wheel
//! turns the other way. The edit, list box, tree view, list view and
//! console window all ask `wheel_lines` for their lines.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use std::collections::HashMap;

/// The delta of a wheel's turn not yet a line, by window.
#[derive(Default)]
struct WheelRemainders(HashMap<u32, i32>);

/// The lines window `hwnd` scrolls for a wheel turn of `delta` (signed,
/// WHEEL_DELTA a notch, positive away from the user): positive scrolls
/// towards the start. `page` is the lines a page of it holds; a turn is
/// never more than a page for each notch of it.
pub fn wheel_lines(ctx: &ApiContext, hwnd: u32, delta: i32, page: i32) -> i32 {
    let mut shared = ctx.shared.borrow_mut();
    let setting = wheel_scroll_lines(&shared.gui);
    let kept = &mut shared.gui.ext.get_mut::<WheelRemainders>().0;
    let before = kept.get(&hwnd).copied().unwrap_or(0);
    let (lines, rest) = wheel_step(setting, before, delta, page);
    if rest == 0 {
        kept.remove(&hwnd);
    } else {
        kept.insert(hwnd, rest);
    }
    lines
}

/// `wheel_lines` without the window: the lines for the setting, the
/// delta kept so far and this turn, and the delta kept after.
pub fn wheel_step(setting: u32, kept: i32, delta: i32, page: i32) -> (i32, i32) {
    let page = page.max(1) as i64;
    if setting == 0 || delta == 0 {
        return (0, 0);
    }
    let kept = if kept != 0 && (kept < 0) != (delta < 0) { 0 } else { kept };
    let total = i64::from(kept) + i64::from(delta);
    let unit = i64::from(WHEEL_DELTA);
    let cap = page * ((total.abs() + unit - 1) / unit).max(1);
    if setting == u32::MAX {
        let notches = total / unit;
        return ((notches * page) as i32, (total - notches * unit) as i32);
    }
    let lines = total * i64::from(setting) / unit;
    if lines.abs() > cap {
        return ((cap * lines.signum()) as i32, 0);
    }
    let rest = if lines == 0 { total } else { total - lines * unit / i64::from(setting) };
    (lines as i32, rest as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notch_is_the_lines_set_a_page_or_nothing() {
        assert_eq!(wheel_step(3, 0, 120, 20), (3, 0));
        assert_eq!(wheel_step(1, 0, -120, 20), (-1, 0));
        assert_eq!(wheel_step(5, 0, 120, 20), (5, 0));
        assert_eq!(wheel_step(0, 0, 120, 20), (0, 0));
        assert_eq!(wheel_step(u32::MAX, 0, 120, 20), (20, 0));
        assert_eq!(wheel_step(u32::MAX, 0, -240, 20), (-40, 0));
        // Never more than a page a notch.
        assert_eq!(wheel_step(1000, 0, 120, 7), (7, 0));
        assert_eq!(wheel_step(1000, 0, -240, 7), (-14, 0));
    }

    #[test]
    fn small_deltas_add_up_and_the_other_direction_starts_again() {
        assert_eq!(wheel_step(3, 0, 30, 20), (0, 30));
        assert_eq!(wheel_step(3, 30, 30, 20), (1, 20));
        assert_eq!(wheel_step(3, 20, 30, 20), (1, 10));
        assert_eq!(wheel_step(3, 30, -30, 20), (0, -30));
        assert_eq!(wheel_step(u32::MAX, 0, 60, 20), (0, 60));
        assert_eq!(wheel_step(u32::MAX, 60, 60, 20), (20, 0));
        assert_eq!(wheel_step(0, 30, 30, 20), (0, 0));
    }

    #[test]
    fn the_remainder_is_kept_by_window() {
        let ctx = ApiContext::default();
        assert_eq!(wheel_lines(&ctx, 1, 20, 10), 0);
        assert_eq!(wheel_lines(&ctx, 2, 20, 10), 0);
        assert_eq!(wheel_lines(&ctx, 1, 20, 10), 1);
        assert_eq!(wheel_lines(&ctx, 2, -20, 10), 0);
        assert_eq!(wheel_lines(&ctx, 2, -20, 10), -1);
    }
}
