//! What the desktop's frames cost (#1770): each frame's time by phase,
//! frames and pointer reports in the last whole second, and when the next
//! frame is due. Read on Settings' About page ("Display"), so that one
//! look on a computer without a serial port tells which part is slow.
//! Pure: the clock is passed in (microseconds).

use alloc::string::String;

/// The parts of a frame, in the order they run: input (what the desktop's
/// step did before drawing: the mouse and keyboard read, routed to the
/// programs), background (the wallpaper, icons and shell windows behind),
/// programs (their windows looked at, with their locks), windows (drawn
/// into the frame), uncovered (video layers, and the background where no
/// window is), shell (its windows, taskbar and menus on top), show (the
/// frame compared with the screen, the parts that changed copied to the
/// framebuffer).
pub const PHASES: [&str; 7] = ["input", "background", "programs", "windows", "uncovered", "shell", "show"];

const SECOND: u64 = 1_000_000;

/// How often a program's change reaches the screen while the user is
/// moving something, scrolls or types, or while the frames are cheap
/// (`rate::Rate::fast`): every refresh of a 60 Hz panel. A firmware
/// framebuffer says nothing of its refresh; 60 Hz is what laptop panels
/// run at.
pub const INTERACTIVE_PERIOD_US: u64 = 16_667;
/// Otherwise (a program animating by itself whose frames are dear: a
/// video, a large picture), at most 30 frames a second, so that the
/// desktop holds the programs' locks less often (#219, #270).
pub const IDLE_PERIOD_US: u64 = 33_000;
/// With programs running, a frame once a second in any case.
pub const HEARTBEAT_US: u64 = 1_000_000;

/// Whether a frame is due for the programs at `now`, the last one shown at
/// `last_frame`: `interactive` when they are shown at the display's rate
/// (`rate::Rate::fast`: a window dragged, a page scrolled, cheap frames),
/// `changed` when a program changed what it shows (asked only when the
/// period has passed: asking clears it). None while `hidden`: a secure
/// screen (log-on, locked, User Account Control) covers every program, so
/// their changes show nothing new; the step that closes it draws (#1801).
pub fn program_frame_due(now: u64, last_frame: u64, interactive: bool, hidden: bool, changed: impl FnOnce() -> bool) -> bool {
    if hidden {
        return false;
    }
    let since = now.saturating_sub(last_frame);
    let period = if interactive { INTERACTIVE_PERIOD_US } else { IDLE_PERIOD_US };
    since >= period && (since >= HEARTBEAT_US || changed())
}

/// Whether a frame is due at `now` for a window of the shell's that went
/// with the pointer (`waits`), the last one shown at `last_frame`: at the
/// display's rate, as for a program's, not one for each of the mouse's
/// reports (#2272).
pub fn window_frame_due(now: u64, last_frame: u64, waits: bool) -> bool {
    waits && now.saturating_sub(last_frame) >= INTERACTIVE_PERIOD_US
}

/// When the desktop looks for a frame next: when one may be due, at the
/// display's rate (`interactive`) or at half of it. (At half of it too,
/// #2940: a sleep of a whole tick begun before a frame was due ended a
/// tick after it, and a program's change waited up to 35 ms, not 33.)
pub fn next_due(last_frame: u64, interactive: bool) -> Option<u64> {
    let period = if interactive { INTERACTIVE_PERIOD_US } else { IDLE_PERIOD_US };
    Some(last_frame.saturating_add(period))
}

/// What a frame drawn at `now` counts as drawn at, for when the next is
/// due (`program_frame_due`'s `last_frame`): when it was due, a period
/// after the one before, if it came less than half a period late; else
/// `now`. The desktop looks for a frame every millisecond or two, so each
/// is drawn a little after it is due: counted from when it was drawn, the
/// frames of a drag came every 17 to 19 ms, 55 a second on a 60 Hz panel,
/// which repeats one frame in twelve.
pub fn frame_slot(now: u64, last_frame: u64, interactive: bool) -> u64 {
    let period = if interactive { INTERACTIVE_PERIOD_US } else { IDLE_PERIOD_US };
    let slot = last_frame.saturating_add(period);
    if slot <= now && now - slot < period / 2 {
        slot
    } else {
        now
    }
}

/// One second's frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Second {
    pub frames: u32,
    /// Microseconds spent in each phase, all frames together.
    pub sum: [u64; 7],
    /// The longest of each phase.
    pub max: [u64; 7],
    /// The longest frame, all phases.
    pub worst: u64,
    /// The longest time from one frame to the next.
    pub worst_gap: u64,
    /// Reports from the mouse or touchpad (each a move, a button or the
    /// wheel), shown or not.
    pub pointer_reports: u32,
    /// Pixels sent to the framebuffer.
    pub pixels: u64,
    /// Frames of which only a part was composed (the windows that moved
    /// or drew, `damage`).
    pub part: u32,
}

impl Second {
    /// The average of phase `phase` over the frames, microseconds.
    pub fn average(&self, phase: usize) -> u64 {
        if self.frames == 0 {
            0
        } else {
            self.sum[phase] / u64::from(self.frames)
        }
    }

    /// The average frame, all phases.
    pub fn average_total(&self) -> u64 {
        if self.frames == 0 {
            0
        } else {
            self.sum.iter().sum::<u64>() / u64::from(self.frames)
        }
    }
}

/// How far back the busiest second is looked for: long enough to drag a
/// window and then open Settings' About page.
pub const RECENT_US: u64 = 60 * SECOND;
const HISTORY: usize = 8;

/// The counters: the second going on, the last whole one, and the busiest
/// recent ones (by pointer reports: a drag), each with when it began.
#[derive(Debug, Default)]
pub struct Counters {
    started: u64,
    current: Second,
    last: Second,
    last_frame: Option<u64>,
    /// The seconds with the most pointer reports lately.
    busy: [(u64, Second); HISTORY],
}

const ZERO: Second = Second { frames: 0, sum: [0; 7], max: [0; 7], worst: 0, worst_gap: 0, pointer_reports: 0, pixels: 0, part: 0 };

impl Counters {
    pub const fn new() -> Self {
        Self { started: 0, current: ZERO, last: ZERO, last_frame: None, busy: [(0, ZERO); HISTORY] }
    }

    /// The second going on ends at `now` if it has run a second: it is the
    /// last one (a second with nothing in it if more than one went by).
    fn roll(&mut self, now: u64) -> bool {
        let gone = now.saturating_sub(self.started);
        if gone < SECOND {
            return false;
        }
        let ended = core::mem::take(&mut self.current);
        self.last = if gone < 2 * SECOND { ended } else { Second::default() };
        if ended.pointer_reports > 0 {
            // In place of one gone by, else the quietest.
            let at = self.started;
            let slot = (0..HISTORY)
                .min_by_key(|&i| {
                    let (when, s) = &self.busy[i];
                    if when + RECENT_US <= at || s.pointer_reports == 0 {
                        (0, 0)
                    } else {
                        (1, s.pointer_reports)
                    }
                })
                .unwrap_or(0);
            if self.busy[slot].0 + RECENT_US <= at || self.busy[slot].1.pointer_reports <= ended.pointer_reports {
                self.busy[slot] = (at, ended);
            }
        }
        self.started = now - gone % SECOND;
        true
    }

    /// Of the whole seconds in the last [`RECENT_US`] before `now`, the one
    /// with the most pointer reports (a window dragged), and how long ago
    /// it began.
    pub fn busiest(&mut self, now: u64) -> Option<(u64, Second)> {
        self.roll(now);
        self.busy
            .iter()
            .filter(|(when, s)| s.pointer_reports > 0 && when + RECENT_US > now)
            .max_by_key(|(when, s)| (s.pointer_reports, *when))
            .map(|&(when, s)| (now - when, s))
    }

    /// A frame shown at `now` (its end) that took `phases` microseconds,
    /// `pixels` of it sent to the screen. True when a second ended.
    pub fn frame(&mut self, now: u64, phases: [u64; 7], pixels: usize) -> bool {
        let rolled = self.roll(now);
        let s = &mut self.current;
        s.frames += 1;
        let mut total = 0;
        for (i, &us) in phases.iter().enumerate() {
            s.sum[i] += us;
            s.max[i] = s.max[i].max(us);
            total += us;
        }
        s.worst = s.worst.max(total);
        if let Some(before) = self.last_frame.replace(now) {
            s.worst_gap = s.worst_gap.max(now.saturating_sub(before));
        }
        s.pixels += pixels as u64;
        rolled
    }

    /// The frame just counted ([`frame`](Self::frame)) was composed only
    /// in part.
    pub fn part_frame(&mut self) {
        self.current.part += 1;
    }

    /// A report from the mouse or touchpad at `now`.
    pub fn pointer_report(&mut self, now: u64) {
        self.roll(now);
        self.current.pointer_reports += 1;
    }

    /// The last whole second as of `now`.
    pub fn last_second(&mut self, now: u64) -> Second {
        self.roll(now);
        self.last
    }
}

/// The part of a row that differs between `new` and `old` (as long as
/// each other): from its first changed pixel to past its last, or None
/// when they are the same. Only that part goes to the framebuffer: a
/// window dragged changes its own width of each row it crosses, not the
/// screen's.
pub fn changed_span(new: &[u32], old: &[u32]) -> Option<(usize, usize)> {
    // (Compared a block at a time: slices' equality is a fast memory
    // compare, pixel by pixel is not; most rows of most frames are alike.)
    const BLOCK: usize = 128;
    let n = new.len().min(old.len());
    let mut first = 0;
    while new[first..(first + BLOCK).min(n)] == old[first..(first + BLOCK).min(n)] {
        first += BLOCK;
        if first >= n {
            return None;
        }
    }
    while new[first] == old[first] {
        first += 1;
    }
    let mut end = n;
    while new[end.saturating_sub(BLOCK).max(first)..end] == old[end.saturating_sub(BLOCK).max(first)..end] {
        end = end.saturating_sub(BLOCK).max(first);
    }
    while new[end - 1] == old[end - 1] {
        end -= 1;
    }
    Some((first, end))
}

/// The page attribute table entry an x86 page's entry selects: PWT (bit
/// 3), PCD (bit 4) and PAT (bit 7 of a 4 KiB page's entry, bit 12 of a
/// 2 MiB or 1 GiB one, whose bit 7 says its size).
pub fn pat_entry(entry: u64, large: bool) -> usize {
    let pat = if large { entry >> 12 & 1 } else { entry >> 7 & 1 };
    (pat << 2 | (entry >> 4 & 1) << 1 | (entry >> 3 & 1)) as usize
}

/// What PAT entry `index` of IA32_PAT `pat` makes of memory. Write-combining
/// and uncached are what the memory is whatever the MTRRs say of it; a
/// write-through or write-back framebuffer is slow on real hardware (every
/// write goes out alone, or is cached and evicted).
pub fn memory_type(pat: u64, index: usize) -> &'static str {
    match pat >> (index * 8) & 0x7 {
        0 => "uncached",
        1 => "write-combining",
        4 => "write-through",
        5 => "write-protected",
        6 => "write-back",
        7 => "uncached (UC-)",
        _ => "reserved",
    }
}

/// How an x86 framebuffer page with `entry` (`large`: 2 MiB) is mapped,
/// by IA32_PAT `pat`.
pub fn x86_mapping(pat: u64, entry: u64, large: bool) -> String {
    let index = pat_entry(entry, large);
    alloc::format!("{} (PAT entry {index})", memory_type(pat, index))
}

/// The About page's "Display" text: the screen, how its framebuffer is
/// mapped, the last second's frames, and the busiest recent second's
/// (`busiest`: how long ago it began, and it) by phase: drag a window,
/// then open the page.
pub fn describe(screen: (usize, usize), mapping: &str, last: &Second, busiest: Option<(u64, Second)>) -> String {
    use core::fmt::Write;
    let mut text = alloc::format!("{}x{}, framebuffer {mapping}\n", screen.0, screen.1);
    let _ = write!(text, "last second: {}", second_line(last));
    match busiest {
        Some((ago, s)) => {
            let _ = write!(text, "\nbusiest second lately ({} s ago): {}", ago / SECOND, second_line(&s));
            let _ = write!(text, "\nper frame, average / worst us: whole {} / {}", s.average_total(), s.worst);
            for (i, name) in PHASES.iter().enumerate() {
                let _ = write!(text, "{}{name} {} / {}", if i % 4 == 0 { "\n" } else { ", " }, s.average(i), s.max[i]);
            }
        }
        None => text.push_str("\n(move the pointer, drag a window, then open this page again)"),
    }
    text
}

fn second_line(s: &Second) -> String {
    alloc::format!(
        "{} frames ({} in part), {} pointer reports, {} pixels sent, longest between frames {} ms",
        s.frames,
        s.part,
        s.pointer_reports,
        s.pixels,
        s.worst_gap / 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_window_gets_a_frame_each_refresh_and_an_animation_thirty_a_second() {
        let yes = || true;
        assert!(!program_frame_due(100_000, 90_000, true, false, yes), "10 ms after a frame: not yet");
        assert!(program_frame_due(117_000, 100_000, true, false, yes), "17 ms: the next refresh");
        assert!(!program_frame_due(117_000, 100_000, false, false, yes), "by itself: 30 a second");
        assert!(program_frame_due(134_000, 100_000, false, false, yes));
        assert!(!program_frame_due(134_000, 100_000, true, false, || false), "nothing changed");
        assert!(program_frame_due(1_200_000, 100_000, false, false, || false), "once a second in any case");
    }

    #[test]
    fn the_programs_are_asked_only_when_the_period_has_passed() {
        let mut asked = false;
        program_frame_due(105_000, 100_000, true, false, || {
            asked = true;
            true
        });
        assert!(!asked, "asking clears their flag: not before a frame can follow");
    }

    /// Frames drawn in `span` microseconds by a desktop that looks every
    /// `step` and finds a change each time: counted from when each frame
    /// was drawn (`slots` false, as before #1770's second round), or from
    /// when it was due.
    fn frames_drawn(step: u64, span: u64, slots: bool) -> u32 {
        let (mut last, mut frames, mut now) = (0, 0, 1_000_000);
        while now < 1_000_000 + span {
            if program_frame_due(now, last, true, false, || true) {
                frames += 1;
                last = if slots { frame_slot(now, last, true) } else { now };
            }
            now += step;
        }
        frames
    }

    #[test]
    fn a_drag_gets_sixty_frames_a_second_whatever_the_desktop_s_step() {
        // Ten seconds. Counted from when each was drawn: 59 a second
        // looking every millisecond, 55.6 every two (a sleep of 1 ms ends
        // on the timer's next tick but one), as measured in a VM.
        assert_eq!([1_000, 1_300, 2_000, 3_000].map(|step| frames_drawn(step, 10_000_000, false)), [589, 592, 556, 556]);
        for step in [1_000, 1_300, 2_000, 3_000] {
            assert_eq!(frames_drawn(step, 10_000_000, true), 600, "a look every {step} us");
        }
        // A mouse that reports 1000 times a second, the desktop looking
        // once a report: 100 reports, 6 frames.
        assert_eq!(frames_drawn(1_000, 100_000, true), 6);
    }

    #[test]
    fn a_frame_that_came_late_or_early_starts_the_count_anew() {
        assert_eq!(frame_slot(117_000, 100_000, true), 116_667, "a little late: from when it was due");
        assert_eq!(frame_slot(105_000, 100_000, true), 105_000, "early (the shell changed): from now");
        assert_eq!(frame_slot(130_000, 100_000, true), 130_000, "most of a period late: from now, not two at once");
        assert_eq!(frame_slot(5_000_000, 100_000, true), 5_000_000);
        assert_eq!(frame_slot(134_000, 100_000, false), 133_000, "30 a second by itself");
    }

    #[test]
    fn programs_under_a_secure_screen_get_no_frames() {
        // #1801: under the UAC prompt the programs' drawing (and the
        // heartbeat) recomposed a screen that showed none of it.
        let asked = core::cell::Cell::new(false);
        let changed = || {
            asked.set(true);
            true
        };
        assert!(!program_frame_due(5_000_000, 100_000, true, true, changed), "not even the heartbeat");
        assert!(!program_frame_due(134_000, 100_000, false, true, changed));
        assert!(!asked.get(), "their flag stays for the frame after the screen closes");
        assert!(program_frame_due(134_000, 100_000, false, false, changed), "closed: they are shown again");
    }

    #[test]
    fn a_second_counts_its_frames_and_keeps_each_phase_s_average_and_worst() {
        let mut c = Counters::new();
        c.frame(10, [1, 2, 3, 4, 5, 6, 7], 100);
        c.frame(20_000, [3, 2, 1, 0, 5, 6, 9], 50);
        c.pointer_report(20_010);
        c.pointer_report(20_020);
        assert_eq!(c.last_second(500_000), Second::default(), "the second is not over");
        let s = c.last_second(1_000_000);
        assert_eq!(s.frames, 2);
        assert_eq!(s.average(0), 2);
        assert_eq!(s.max[0], 3);
        assert_eq!(s.max[6], 9);
        assert_eq!(s.worst, 28);
        assert_eq!(s.average_total(), 27);
        assert_eq!(s.worst_gap, 19_990);
        assert_eq!(s.pointer_reports, 2);
        assert_eq!(s.pixels, 150);
    }

    #[test]
    fn a_quiet_second_after_shows_nothing() {
        let mut c = Counters::new();
        c.frame(10, [1; 7], 1);
        assert_eq!(c.last_second(1_500_000).frames, 1);
        assert_eq!(c.last_second(2_100_000).frames, 0, "the second after had none");
        c.frame(2_200_000, [1; 7], 1);
        assert_eq!(c.last_second(5_000_000), Second::default(), "seconds went by with nothing");
    }

    #[test]
    fn only_the_changed_part_of_a_row_goes_to_the_screen() {
        let old = [1, 2, 3, 4, 5, 6];
        assert_eq!(changed_span(&old, &old), None);
        assert_eq!(changed_span(&[1, 2, 9, 4, 9, 6], &old), Some((2, 5)));
        assert_eq!(changed_span(&[0, 2, 3, 4, 5, 0], &old), Some((0, 6)));
        assert_eq!(changed_span(&[1, 2, 3, 4, 5, 7], &old), Some((5, 6)));
        assert_eq!(changed_span(&[], &[]), None);
        // A row of a 1920-pixel screen, a window's span changed.
        let old = vec![7u32; 1920];
        for (x0, x1) in [(0, 1), (63, 65), (127, 129), (128, 256), (100, 1300), (1919, 1920), (0, 1920), (1000, 1001)] {
            let mut new = old.clone();
            new[x0] = 1;
            new[x1 - 1] = 2;
            assert_eq!(changed_span(&new, &old), Some((x0, x1)), "{x0}..{x1}");
        }
        assert_eq!(changed_span(&old, &old), None);
    }

    #[test]
    fn the_framebuffer_s_write_through_bit_alone_is_write_combining_by_otw_s_table() {
        // OTW's IA32_PAT (`paging::load_page_attributes`): WB, WC, UC-, UC,
        // WB, WT, UC-, UC; the power-on one: WB, WT, UC-, UC twice.
        let otw = 0x0007_0406_0007_0106;
        let power_on = 0x0007_0406_0007_0406;
        // A 2 MiB page: present, writable, PWT, huge (bit 7).
        let framebuffer = 1 | 2 | 1 << 3 | 1 << 7;
        assert_eq!(pat_entry(framebuffer, true), 1, "bit 7 of a 2 MiB page is its size, not PAT");
        assert_eq!(x86_mapping(otw, framebuffer, true), "write-combining (PAT entry 1)");
        assert_eq!(x86_mapping(power_on, framebuffer, true), "write-through (PAT entry 1)");
        assert_eq!(x86_mapping(otw, 1 | 2 | 1 << 7, true), "write-back (PAT entry 0)");
        assert_eq!(x86_mapping(otw, 1 | 1 << 3 | 1 << 4, false), "uncached (PAT entry 3)", "a device's registers");
        assert_eq!(pat_entry(1 << 7 | 1 << 3, false), 5, "a 4 KiB page's bit 7 is PAT");
        assert_eq!(pat_entry(1 << 12, true), 4);
    }

    #[test]
    fn the_text_names_the_mapping_and_every_phase() {
        let mut c = Counters::new();
        c.frame(0, [10, 0, 20, 30, 40, 50, 60], 1080);
        c.part_frame();
        c.pointer_report(1);
        let last = c.last_second(1_000_000);
        let text = describe((1920, 1080), "write-combining (PAT entry 1)", &last, c.busiest(3_500_000));
        assert!(text.starts_with("1920x1080, framebuffer write-combining (PAT entry 1)\n"), "{text}");
        assert!(text.contains("last second: 1 frames (1 in part), 1 pointer reports, 1080 pixels sent"), "{text}");
        assert!(text.contains("busiest second lately (3 s ago): 1 frames (1 in part)"), "{text}");
        assert!(text.contains("whole 210 / 210"), "{text}");
        assert!(text.contains("input 10 / 10") && text.contains("show 60 / 60") && text.contains("uncovered 40 / 40"), "{text}");
        let quiet = describe((800, 600), "uncached (PAT entry 3)", &Second::default(), None);
        assert!(quiet.ends_with("(move the pointer, drag a window, then open this page again)"), "{quiet}");
    }

    #[test]
    fn the_busiest_recent_second_is_the_drag_not_the_clicks_after_it() {
        let mut c = Counters::new();
        let second = |c: &mut Counters, start: u64, reports: u32, frames: u32| {
            for i in 0..reports {
                c.pointer_report(start + u64::from(i));
            }
            for i in 0..frames {
                c.frame(start + 1000 + u64::from(i), [100; 7], 10);
            }
        };
        second(&mut c, 10_000_000, 120, 30);
        second(&mut c, 11_000_000, 125, 31);
        second(&mut c, 12_000_000, 3, 2);
        // Many other seconds of a few clicks later: the drag is kept.
        for s in 13..40 {
            second(&mut c, s * 1_000_000, 2, 1);
        }
        let (ago, s) = c.busiest(40_500_000).unwrap();
        assert_eq!((s.pointer_reports, s.frames), (125, 31));
        assert_eq!(ago, 29_500_000);
        // A minute on, it is no longer recent.
        assert!(c.busiest(72_000_000).is_some_and(|(_, s)| s.pointer_reports == 2));
        assert_eq!(c.busiest(200_000_000), None);
    }
}
