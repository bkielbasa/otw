//! Tests of `PBS_MARQUEE` and `PBM_SETMARQUEE` (#2833), held against
//! `scripts/windows-oracle/marq2833.c` (GitHub Actions run 53291763950,
//! Windows Server 2025 and Server 2022, x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::uxtheme::look::{self, Class};

const PBS_MARQUEE: u32 = 0x08;
const PBM_SETPOS: u32 = 0x0402;
const PBM_SETRANGE32: u32 = 0x0406;
const PBM_GETPOS: u32 = 0x0408;
const PBM_SETMARQUEE: u32 = 0x040A;
const PBM_SETSTATE: u32 = 0x0410;
const WM_TIMER: u32 = 0x0113;

const BAR: u32 = 0x300;

fn make_bar(themed: bool, style: u32, (width, height): (i32, i32)) -> (ApiContext, Sparse) {
    const PROGRESS_PROC: u32 = 0x7F00_0700;
    let (_, memory) = crate::win32::nt6::testing::x86();
    let ctx = ApiContext {
        procs: std::rc::Rc::new([(PROGRESS_PROC, "OTW_ProgressProc".to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([("OTW_ProgressProc".to_string(), PROGRESS_PROC)].into_iter().collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd: BAR,
        class: "msctls_progress32".into(),
        wndproc: PROGRESS_PROC,
        style,
        width,
        height,
        visible: true,
        extra: vec![0; 16],
        ..Default::default()
    });
    (ctx, memory)
}

fn timers_of(ctx: &ApiContext, hwnd: u32) -> Vec<(u64, u32, u32)> {
    ctx.shared
        .borrow()
        .gui
        .timers
        .iter()
        .filter(|t| t.hwnd == hwnd)
        .map(|t| (t.id, t.interval, t.proc_va))
        .collect()
}

/// Contiguous `[start, end)` spans along the bar's axis where the painted
/// pixel differs from `track`.
fn painted_spans(ctx: &ApiContext, memory: &mut dyn GuestMemory, vertical: bool, track: u32) -> Vec<(i32, i32)> {
    progress_proc(ctx, memory, BAR, WM_PAINT, 0, 0);
    let shared = ctx.shared.borrow();
    let surface = &shared.gdi.surfaces[&BAR];
    let border = if shared.uxtheme.window_themed(BAR) { 1 } else { 2 };
    let (len, mid) = if vertical {
        (surface.height, surface.width / 2)
    } else {
        (surface.width, surface.height / 2)
    };
    let mut spans = Vec::new();
    let mut i = border;
    while i < len - border {
        let px = if vertical { surface.get(mid, i) } else { surface.get(i, mid) }.unwrap() & 0xFF_FFFF;
        if px != track {
            let start = i;
            while i < len - border {
                let px2 = if vertical { surface.get(mid, i) } else { surface.get(i, mid) }.unwrap() & 0xFF_FFFF;
                if px2 == track {
                    break;
                }
                i += 1;
            }
            spans.push((start, i));
        } else {
            i += 1;
        }
    }
    spans
}

#[test]
fn pbm_setmarquee_answers_true_and_manages_timer_only_for_pbs_marquee() {
    // Without PBS_MARQUEE: always answers 1, leaves last_error and position
    // untouched, and starts no timer (`marq2833.c`, `no_style`).
    let (ctx, mut memory) = make_bar(true, 0, (200, 16));
    progress_proc(&ctx, &mut memory, BAR, PBM_SETRANGE32, 10, 200);
    progress_proc(&ctx, &mut memory, BAR, PBM_SETPOS, 80, 0);
    ctx.shared.borrow_mut().last_error = 0xDEAD;
    for (wp, lp) in [(0, 0), (1, 0), (1, 40), (2, 0), (u32::MAX, 0), (1, u32::MAX)] {
        assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, wp, lp), 1, "{wp} {lp}");
    }
    assert_eq!(ctx.shared.borrow().last_error, 0xDEAD);
    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_GETPOS, 0, 0), 80);
    assert!(timers_of(&ctx, BAR).is_empty());

    // With PBS_MARQUEE: no timer until PBM_SETMARQUEE(non-zero, ...); default
    // interval 30 ms for lParam == 0, clamped to 10..=0x7FFF_FFFF otherwise,
    // id 1, killed by wParam == 0.
    let (ctx, mut memory) = make_bar(true, PBS_MARQUEE, (200, 16));
    assert!(timers_of(&ctx, BAR).is_empty());
    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 0, 0), 1);
    assert!(timers_of(&ctx, BAR).is_empty());

    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0), 1);
    assert_eq!(timers_of(&ctx, BAR), vec![(1, 30, 0)]);

    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 2, 60), 1);
    assert_eq!(timers_of(&ctx, BAR), vec![(1, 60, 0)]);

    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 1), 1);
    assert_eq!(timers_of(&ctx, BAR), vec![(1, 10, 0)]);

    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, u32::MAX), 1);
    assert_eq!(timers_of(&ctx, BAR), vec![(1, 0x7FFF_FFFF, 0)]);

    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 0, 50), 1);
    assert!(timers_of(&ctx, BAR).is_empty());
}

#[test]
fn style_changes_and_setpos_on_pbs_marquee_reset_position_and_stop_timer() {
    let (ctx, mut memory) = make_bar(true, 0, (200, 16));
    progress_proc(&ctx, &mut memory, BAR, PBM_SETRANGE32, 10, 200);
    progress_proc(&ctx, &mut memory, BAR, PBM_SETPOS, 80, 0);

    let set_style = |ctx: &ApiContext, memory: &mut Sparse, style: u32| {
        crate::win32::dispatch_with_memory(
            ctx,
            memory,
            "USER32.dll",
            &ImportName::ByName("SetWindowLongA".into()),
            &[BAR, (-16i32) as u32, style],
            0,
        )
        .unwrap();
    };

    // Dynamically adding PBS_MARQUEE resets pos to min (10) without starting
    // the timer until PBM_SETMARQUEE(TRUE, ...) (`dyn_add_style`).
    set_style(&ctx, &mut memory, PBS_MARQUEE);
    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_GETPOS, 0, 0), 10);
    assert!(timers_of(&ctx, BAR).is_empty());

    // PBM_SETPOS on a PBS_MARQUEE bar keeps pos at min.
    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETPOS, 120, 0), 10);
    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_GETPOS, 0, 0), 10);

    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0), 1);
    assert_eq!(timers_of(&ctx, BAR), vec![(1, 30, 0)]);

    // Dynamically removing PBS_MARQUEE stops the timer and leaves pos at min.
    set_style(&ctx, &mut memory, 0);
    assert!(timers_of(&ctx, BAR).is_empty());
    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_GETPOS, 0, 0), 10);
}

#[test]
fn themed_horizontal_marquee_stays_empty_when_off_and_steps_and_wraps_on_wm_timer() {
    let (ctx, mut memory) = make_bar(true, PBS_MARQUEE, (200, 16));
    let track = look::look(Class::Progress, 1, 1).unwrap().fill.unwrap();
    let normal_fill = look::look(Class::Progress, 5, 1).unwrap().fill.unwrap();

    // Before PBM_SETMARQUEE(TRUE, ...): empty track.
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![]);

    // Right after PBM_SETMARQUEE(TRUE, ...): 6 px entering at the left, and
    // WM_PAINT is idempotent without a timer tick.
    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0), 1);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(1, 7)]);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(1, 7)]);
    assert_eq!(ctx.shared.borrow().gdi.surfaces[&BAR].get(3, 8).unwrap() & 0xFF_FFFF, normal_fill);

    // 19 ticks grow the block 6 px at a time to its full 120 px ([1..121));
    // tick 20 slides it to [7..127).
    for _ in 0..19 {
        progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    }
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(1, 121)]);
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(7, 127)]);

    // Advance to the end of the 198 px content area: tick 51 has [193..199),
    // tick 52 is the one empty tick between passes, tick 53 wraps to [1..7).
    for _ in 20..51 {
        progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    }
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(193, 199)]);
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![]);
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(1, 7)]);

    // PBM_SETSTATE colours the marquee block in PBST_ERROR and PBST_PAUSED.
    progress_proc(&ctx, &mut memory, BAR, PBM_SETSTATE, 2, 0);
    progress_proc(&ctx, &mut memory, BAR, WM_PAINT, 0, 0);
    assert_eq!(ctx.shared.borrow().gdi.surfaces[&BAR].get(3, 8).unwrap() & 0xFF_FFFF, look::PROGRESS_ERROR);
    progress_proc(&ctx, &mut memory, BAR, PBM_SETSTATE, 3, 0);
    progress_proc(&ctx, &mut memory, BAR, WM_PAINT, 0, 0);
    assert_eq!(ctx.shared.borrow().gdi.surfaces[&BAR].get(3, 8).unwrap() & 0xFF_FFFF, look::PROGRESS_PAUSED);

    // Re-sending PBM_SETMARQUEE(TRUE, ...) mid-run resets to [1..7);
    // PBM_SETMARQUEE(FALSE, 0) clears the themed bar to empty.
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(1, 13)]);
    progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(1, 7)]);
    progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 0, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![]);
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![]);
}

#[test]
fn themed_vertical_marquee_climbs_from_bottom_and_wraps() {
    let (ctx, mut memory) = make_bar(true, PBS_VERTICAL | PBS_MARQUEE, (16, 100));
    let track = look::look(Class::Progress, 2, 1).unwrap().fill.unwrap();

    assert_eq!(painted_spans(&ctx, &mut memory, true, track), vec![]);
    progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, true, track), vec![(93, 99)]);
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, true, track), vec![(87, 99)]);

    // For inner height 98, cycle is (98 + 120 + 5) / 6 = 37: tick 35 has
    // [1..3), tick 36 is empty, tick 37 wraps back to [93..99).
    for _ in 1..35 {
        progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    }
    assert_eq!(painted_spans(&ctx, &mut memory, true, track), vec![(1, 3)]);
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, true, track), vec![]);
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, true, track), vec![(93, 99)]);
}

#[test]
fn unthemed_horizontal_and_vertical_marquees_step_and_wrap_around_continuously() {
    let track = sys_color(15);

    // Horizontal 200x16 unthemed: inner is [2..198) (len 196), 5 chunks = 40 px,
    // stepping 8 px per tick and wrapping across 198 -> 2 (`v6_unthemed_h`).
    let (ctx, mut memory) = make_bar(false, PBS_MARQUEE, (200, 16));
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(2, 10)]);
    assert_eq!(ctx.shared.borrow().gdi.surfaces[&BAR].get(4, 8).unwrap() & 0xFF_FFFF, sys_color(13));

    assert_eq!(progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0), 1);
    assert_eq!(timers_of(&ctx, BAR), vec![(1, 30, 0)]);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(2, 10)]);

    for expected_right in [18, 26, 34, 42] {
        progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
        assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(2, expected_right)]);
    }
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(10, 50)]);

    // At tick 24: start = (25 * 8 - 40) % 196 = 160, 160 + 40 = 200 > 196 ->
    // wraps into [2..6) and [162..198).
    for _ in 5..24 {
        progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    }
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(2, 6), (162, 198)]);

    // Stopping keeps the unthemed block at its current place (`off_after_on`).
    progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 0, 0);
    assert!(timers_of(&ctx, BAR).is_empty());
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(2, 6), (162, 198)]);

    // Vertical 16x200 unthemed: starts at bottom [190..198), climbs 8 px/tick,
    // and wraps from top 2 back to bottom 198 (`v6_unthemed_v`).
    let (ctx, mut memory) = make_bar(false, PBS_VERTICAL | PBS_MARQUEE, (16, 200));
    progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, true, track), vec![(190, 198)]);
    for _ in 0..24 {
        progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    }
    assert_eq!(painted_spans(&ctx, &mut memory, true, track), vec![(2, 38), (194, 198)]);

    // Narrow 40x16 unthemed bar: inner len 36, capped to 36 / 3 = 12 px.
    let (ctx, mut memory) = make_bar(false, PBS_MARQUEE, (40, 16));
    progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0);
    progress_proc(&ctx, &mut memory, BAR, WM_TIMER, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, track), vec![(6, 18)]);
}

#[test]
fn set_window_theme_off_high_stylechanged_and_ncdestroy_clean_up() {
    // A themed process whose bar was themed off via SetWindowTheme(bar, L"", L"")
    // draws the unthemed marquee (`marq2833.c`, `v6_unthemed`).
    let (ctx, mut memory) = make_bar(true, PBS_MARQUEE, (200, 16));
    ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(BAR);
    progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0);
    assert_eq!(painted_spans(&ctx, &mut memory, false, sys_color(15)), vec![(2, 10)]);

    // 64-bit WM_STYLECHANGED with STYLESTRUCT above 4 GiB stops the timer when
    // PBS_MARQUEE is cleared.
    let mut high = crate::win32::nt6::testing::High::new();
    ctx.shared.borrow_mut().x64 = true;
    progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0);
    assert_eq!(timers_of(&ctx, BAR), vec![(1, 30, 0)]);
    let ss = 0x2_4000_0100u64;
    high.write_u32_at(ss, PBS_MARQUEE).unwrap();
    high.write_u32_at(ss + 4, 0).unwrap();
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(BAR) {
        w.style = 0;
    }
    crate::win32::x64::with_whole(&ctx, &[0x007D, (-16i64) as u64, ss], || {
        progress_proc(&ctx, &mut high, BAR, 0x007D, (-16i32) as u32, ss as u32)
    });
    assert!(timers_of(&ctx, BAR).is_empty());

    // WM_NCDESTROY drops marquee state and kills any active timer.
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(BAR) {
        w.style = PBS_MARQUEE;
    }
    progress_proc(&ctx, &mut memory, BAR, PBM_SETMARQUEE, 1, 0);
    assert_eq!(timers_of(&ctx, BAR), vec![(1, 30, 0)]);
    progress_proc(&ctx, &mut memory, BAR, 0x0082, 0, 0);
    assert!(timers_of(&ctx, BAR).is_empty());
    assert!(!ctx.shared.borrow().gui.ext.find::<Marquees>().is_some_and(|m| m.0.contains_key(&BAR)));
}
