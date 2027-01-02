//! Scripted input and screenshots for tests and runs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A timed scripted wait (`t n`) that is over lets the script go on even
/// while the program keeps busy (timers, painting). A script that starts
/// with one starts at the program's first look for a message, busy or
/// not: 7-Zip's benchmark (`7zG b`) is never idle, its worker thread
/// always ready to run, and its script never began (#2004).
pub(super) fn advance_timed_script(ctx: &ApiContext, memory: &dyn GuestMemory) {
    let (timed_out, unread) = {
        let shared = ctx.shared.borrow();
        (shared.gui.script_until.is_some_and(|until| std::time::Instant::now() >= until), shared.gui.script.is_none())
    };
    // Read once: this runs on every look for a message, and a variable
    // read costs an allocation on a Windows host (#397).
    static STARTS_TIMED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let starts = unread && *STARTS_TIMED.get_or_init(|| starts_with_timed_wait(&std::env::var("OTW_INPUT").unwrap_or_default()));
    if (timed_out || starts) && !memory.has_host() {
        while feed_script(ctx) {
            let shared = ctx.shared.borrow();
            if shared.gui.script_wait > 0 || shared.gui.script_until.is_some() {
                break;
            }
        }
    }
}

/// A thread that waits for its messages with none there lets the others
/// run; whether it is to look again at once. The headless runner's script
/// goes on when nobody else can run, but a thread with a host stack of
/// its own (every one but the first) never learns that: it gives its turn
/// away and has it back (`Turns::GaveAway`). Such a thread takes the next
/// step here, when it is due, as one in MsgWaitForMultipleObjects does.
/// JavaFX's user interface runs on such a thread: with PDFsam's file
/// dialog up the script stood still for good, and the program looked
/// frozen (#2976).
pub(super) fn run_others_or_script(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    use crate::win32::sync::Turns;
    let turns = crate::win32::sync::give_turns(ctx, memory);
    if turns == Turns::GaveAway && !memory.has_host() {
        let due = ctx.shared.borrow().gui.script_until.is_none_or(|until| std::time::Instant::now() >= until);
        if due {
            feed_script(ctx);
        }
    }
    turns != Turns::Nobody
}

/// Which thread among those pumping messages (`GuiState::script_pumps`)
/// feeds the headless script (#2998): the active or focused window's
/// thread when that thread pumps messages, else the first thread if it
/// pumps messages, else the first worker that does. With
/// `OTW_PARALLEL_THREADS=1` a dialog on a worker thread then feeds the
/// script when the first thread waits on something else (or sits idle
/// behind the dialog), without a background worker running ahead when the
/// first thread feeds it.
fn script_feeder(gui: &GuiState) -> Option<u32> {
    let focus = if gui.focus_hwnd != 0 { gui.focus_hwnd } else { gui.active_hwnd };
    let owner = gui.window(focus).map(|w| w.thread).filter(|&t| t != 0);
    if let Some(owner) = owner.filter(|owner| gui.script_pumps.iter().any(|&(t, _)| t == *owner)) {
        return Some(owner);
    }
    gui.script_pumps
        .iter()
        .find(|&&(_, worker)| !worker)
        .or_else(|| gui.script_pumps.first())
        .map(|&(t, _)| t)
}

/// Note that `memory`'s thread waits for messages, and return whether it is
/// the one thread of the process that feeds the headless script (#2998).
pub fn may_feed_script(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    if memory.has_host() {
        return false;
    }
    let (thread, worker) = (memory.current_thread(), memory.is_worker());
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    if !gui.script_pumps.iter().any(|&(t, _)| t == thread) {
        gui.script_pumps.push((thread, worker));
    }
    script_feeder(gui) == Some(thread)
}

/// `thread` is blocking on something other than messages (or ended):
/// another message-pumping thread may take over feeding the script (#2998).
pub fn leaves_script_pump(ctx: &ApiContext, thread: u32) {
    ctx.shared.borrow_mut().gui.script_pumps.retain(|&(t, _)| t != thread);
}

/// What one idle look of `fetch_message` did with the headless script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScriptLook {
    /// Display attached, another thread feeds it, or nothing left to feed.
    None,
    /// A timed step (`t`, `f`, `c`, `p`) is still counting down.
    Waiting,
    /// One step was fed.
    Fed,
}

/// Take at most one due step of the headless script for `fetch_message`.
pub(super) fn step_script_in_fetch(ctx: &ApiContext, memory: &dyn GuestMemory) -> ScriptLook {
    if !may_feed_script(ctx, memory) {
        return ScriptLook::None;
    }
    let due = ctx.shared.borrow().gui.script_until.is_none_or(|until| std::time::Instant::now() >= until);
    if !due {
        return ScriptLook::Waiting;
    }
    if feed_script(ctx) {
        ScriptLook::Fed
    } else {
        ScriptLook::None
    }
}

/// Whether a script (`OTW_INPUT`) begins with a timed wait (`t n`).
pub(crate) fn starts_with_timed_wait(script: &str) -> bool {
    let first = script.split(';').map(str::trim).find(|c| !c.is_empty()).unwrap_or("");
    let mut words = first.split_whitespace();
    words.next() == Some("t") && words.next().is_some_and(|n| n.parse::<f64>().is_ok())
}

/// How often the scripted input's `f` step looks at the foreground window.
pub(super) const FOREGROUND_POLL_MS: u64 = 100;

/// What one look of a waiting step of the script (`f`, `c`, `p`) found.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Look {
    /// Not yet: what is left of the step, to look again.
    Again(String),
    /// Met (or not a step): the script goes on.
    Done,
    /// The time is up: told; the script goes on as written, or with
    /// `OTW_INPUT_FAIL_FAST` it ends here ([`drop_after_out_of_time`]).
    OutOfTime,
}

/// One look of the scripted step `f text [seconds]` at the foreground
/// window (`(class, title)`, None: none): what is left of the step, to look
/// again in [`FOREGROUND_POLL_MS`], or the window is there, or the time
/// is up. A fixed `t n` before a key meant for a dialog let the
/// keys go to the window under it when the dialog came late on a busy
/// host, and the run never ended (#408).
pub(crate) fn foreground_step(command: &str, foreground: Option<(&str, &str)>) -> Look {
    let mut parts = command.split_whitespace().skip(1);
    let text = parts.next().unwrap_or("");
    let seconds = parts.next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(30.0);
    let there = foreground.is_some_and(|(class, title)| !text.is_empty() && (class.eq_ignore_ascii_case(text) || title.starts_with(text)));
    if std::env::var_os("OTW_TRACE_INPUT").is_some() && (there || seconds <= 0.0) {
        eprintln!("[script] f {text}: {:?} in the foreground", foreground);
    }
    if there {
        return Look::Done;
    }
    if seconds <= 0.0 {
        eprintln!("[script] f {text}: not in the foreground in time ({foreground:?} is)");
        return Look::OutOfTime;
    }
    let left = (seconds - FOREGROUND_POLL_MS as f64 / 1000.0).max(0.0);
    Look::Again(format!("f {text} {left:.1}"))
}

/// How often the scripted input's screen steps (`c`, `p`) look at the
/// screen.
pub(super) const SCREEN_POLL_MS: u64 = 250;

/// The pixels a screen step (`c`, `p`) counts in its rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScreenTest {
    /// `c`: those that differ from the script's mark (its last `s`).
    Changed,
    /// `p RRGGBB`: those of this colour.
    Colour(u32),
    /// `p <N`: those darker than N (red + green + blue below N: text).
    Darker(u32),
}

/// A screen step of the scripted input: wait until at least `min` pixels
/// of the rectangle pass `test`, `seconds` at most.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScreenWait {
    pub rect: [i32; 4],
    pub test: ScreenTest,
    pub min: usize,
    pub seconds: f64,
}

/// `c x y w h min [seconds]` or `p x y w h colour min [seconds]` (colour
/// `RRGGBB` or `<N`), the seconds 60 if not given; None if it is not one.
pub(crate) fn parse_screen_wait(command: &str) -> Option<ScreenWait> {
    let parts: Vec<&str> = command.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let (test, rest) = match parts[0] {
        "c" => (ScreenTest::Changed, &parts[5..]),
        "p" => {
            let colour = parts.get(5)?;
            let test = match colour.strip_prefix('<') {
                Some(level) => ScreenTest::Darker(level.parse().ok()?),
                None => ScreenTest::Colour(u32::from_str_radix(colour.trim_start_matches('#'), 16).ok()? & 0xFF_FFFF),
            };
            (test, parts.get(6..)?)
        }
        _ => return None,
    };
    let mut rect = [0; 4];
    for (i, v) in rect.iter_mut().enumerate() {
        *v = parts[i + 1].parse().ok()?;
    }
    let min = rest.first()?.parse().ok()?;
    let seconds = match rest.get(1) {
        Some(s) => s.parse().ok()?,
        None => 60.0,
    };
    if rest.len() > 2 {
        return None;
    }
    Some(ScreenWait { rect, test, min, seconds })
}

/// How many pixels of `screen` in the step's rectangle pass its test
/// (`mark`: what `c` compares with; a pixel the mark does not have
/// counts as changed).
pub(crate) fn screen_count(wait: &ScreenWait, screen: &Surface, mark: Option<&Surface>) -> usize {
    let [x, y, w, h] = wait.rect;
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = (x.saturating_add(w).min(screen.width), y.saturating_add(h).min(screen.height));
    let mut count = 0;
    for row in y0..y1 {
        for column in x0..x1 {
            let pixel = screen.pixels[(row * screen.width + column) as usize] & 0xFF_FFFF;
            count += usize::from(match wait.test {
                ScreenTest::Changed => match mark {
                    Some(mark) if column < mark.width && row < mark.height => mark.pixels[(row * mark.width + column) as usize] & 0xFF_FFFF != pixel,
                    _ => true,
                },
                ScreenTest::Colour(colour) => pixel == colour,
                ScreenTest::Darker(level) => (pixel >> 16 & 0xFF) + (pixel >> 8 & 0xFF) + (pixel & 0xFF) < level,
            });
        }
    }
    count
}

/// One look of a screen step (`c`, `p`) at the screen: what is left of
/// the step, to look again in [`SCREEN_POLL_MS`], or enough pixels pass
/// (or it is not a step: skipped), or the time is up (told; the test's
/// own checks fail). A fixed `t n`
/// before a screenshot was not enough on a loaded host: ILSpy's tree and
/// search were drawn after the screenshot (#476). The time left counts
/// the looks, so a program too busy to look for input does not use it up.
pub(crate) fn screen_step(command: &str, screen: &Surface, mark: Option<&Surface>) -> Look {
    let Some(wait) = parse_screen_wait(command) else {
        eprintln!("[script] {command}: not a screen step; the script goes on");
        return Look::Done;
    };
    let count = screen_count(&wait, screen, mark);
    let trace = std::env::var_os("OTW_TRACE_INPUT").is_some();
    if count >= wait.min {
        if trace {
            eprintln!("[script] {command}: {count} pixels");
        }
        return Look::Done;
    }
    if wait.seconds <= 0.0 {
        eprintln!("[script] {command}: {count} pixels in time, not {}", wait.min);
        return Look::OutOfTime;
    }
    let left = (wait.seconds - SCREEN_POLL_MS as f64 / 1000.0).max(0.0);
    let keep = if wait.test == ScreenTest::Changed { 6 } else { 7 };
    let head: Vec<&str> = command.split_whitespace().take(keep).collect();
    Look::Again(format!("{} {left:.2}", head.join(" ")))
}

/// Whether a script's step out of time ends the script
/// (`OTW_INPUT_FAIL_FAST=1`, set by the real-program tests), rather than
/// letting it go on step by step, each waiting out its own deadline:
/// ILSpy's test, its steps 300-900 s each, held a job slot for its whole
/// hour when ILSpy drew nothing (#745).
fn fail_fast() -> bool {
    std::env::var_os("OTW_INPUT_FAIL_FAST").is_some_and(|v| !v.is_empty() && v != "0")
}

/// What is left of a script after a step ran out of time, with
/// `OTW_INPUT_FAIL_FAST`: its screenshots (`s`, taken at once, for the
/// test's checks to fail on) and its `q`. Returns how many steps went.
pub(crate) fn drop_after_out_of_time(script: &mut std::collections::VecDeque<String>) -> usize {
    let before = script.len();
    script.retain(|step| matches!(step.split_whitespace().next(), Some("s" | "q")));
    before - script.len()
}

/// Where to write the step that ended a script (`OTW_INPUT_FAIL_FILE`,
/// with `OTW_INPUT_FAIL_FAST`), if anywhere.
fn fail_file() -> Option<String> {
    std::env::var("OTW_INPUT_FAIL_FILE").ok().filter(|path| !path.is_empty())
}

/// A step of the script ran out of time: the script goes on as written,
/// or (`fail_fast`: `OTW_INPUT_FAIL_FAST`) ends here, and the step is
/// written to `fail_file` (`OTW_INPUT_FAIL_FILE`): a test whose program
/// ends only through the script's last keys (a WPF window closed with
/// Escape) learns there that it will not, and fails at once rather than
/// waiting out its own deadline for the program's end (#758).
pub(crate) fn out_of_time(gui: &mut GuiState, command: &str, fail_fast: bool, fail_file: Option<&str>) {
    if !fail_fast {
        eprintln!("[script] {command}: out of time; the script goes on");
        return;
    }
    let dropped = drop_after_out_of_time(script(gui));
    eprintln!("[script] {command}: out of time; the script ends here (OTW_INPUT_FAIL_FAST): {dropped} steps after it dropped, its screenshots taken and its q kept");
    if let Some(path) = fail_file {
        let _ = std::fs::write(path, format!("{command}\n"));
    }
}

/// Scripted input for headless runs (`OTW_INPUT`), e.g.
/// `m 100 120; d; m 200 220; u; k 65 a; w 2; s /tmp/shot.ppm`:
/// `t n` waits n seconds (and goes on even while the program is busy),
/// `m x y` move (`m #id x y`: to x, y in the foreground window's
/// control with that id, as [`control_point`] finds it), `d`/`u` left button, `rd`/`ru` right button,
/// `mw delta [h]` the wheel (120 a notch), `k vk [ch]`
/// key press and release, `w n` wait n idle rounds, `s path` screenshot,
/// `f text [n]` wait (up to n seconds, 30 if not given) until the
/// foreground window has the class `text` or a title that starts so
/// (a dialog a key opens comes up when it comes up: #408), `q` end OTW
/// (every program) at once.
/// Screen steps wait for the program to have drawn something, up to n
/// seconds (60 if not given), rather than a fixed time (#476):
/// `c x y w h min [n]` until at least `min` pixels of the rectangle differ
/// from the screen at the last `s` (`s` without a path only takes that
/// mark; with no mark, the screen as the step starts), and
/// `p x y w h colour min [n]` until at least `min` of them are `colour`
/// (`RRGGBB`) or, as `<N`, darker than N (red + green + blue: text).
/// Out of time, they say so and the script goes on; with
/// `OTW_INPUT_FAIL_FAST=1` (`f` too) only its `s` and `q` steps do, at
/// once (#745), and `OTW_INPUT_FAIL_FILE`, if set, gets the step (#758).
/// Returns true if an event was fed.
pub fn feed_script(ctx: &ApiContext) -> bool {
    // Lent to a program this one started, until that ends (or, while this
    // one's window is the foreground one, until that looks for input).
    if !crate::win32::spawn::reclaim_script(ctx) && !crate::win32::spawn::take_back_unclaimed(ctx) {
        return false;
    }
    let mut shared = ctx.shared.borrow_mut();
    script(&mut shared.gui);
    if shared.gui.script_wait > 0 {
        shared.gui.script_wait -= 1;
        return true;
    }
    if let Some(until) = shared.gui.script_until {
        if std::time::Instant::now() < until {
            drop(shared);
            // Without the process's lock: a thread on a CPU of its own
            // (OTW_PARALLEL_THREADS=1, bare metal) cannot make a call
            // while it is held, and the thread feeding the script loops
            // here for the whole timed step. NSIS's installing thread
            // made one call every `t` of the script, the 5 s of a step,
            // and Notepad++'s setup ran out of script before it had
            // installed (#415).
            crate::kernel::lock::unlocked(|| std::thread::sleep(std::time::Duration::from_millis(5)));
            return true;
        }
        shared.gui.script_until = None;
    }
    let Some(command) = shared.gui.script.as_mut().and_then(|s| s.pop_front()) else {
        return false;
    };
    // Input goes to the foreground window's process (#134).
    let pid = shared.pid;
    let left = shared.gui.script.as_ref().is_some_and(|steps| !steps.is_empty());
    let to = crate::win32::kobj::with(|k| {
        k.note_script(pid, left);
        crate::win32::spawn::script_destination(k, pid, &command)
    });
    if let Some(to) = to {
        drop(shared);
        crate::win32::spawn::hand_over(ctx, to, command);
        return true;
    }
    if command.split_whitespace().next() == Some("f") {
        let foreground = crate::win32::kobj::with(|k| k.foreground_top_level());
        match foreground_step(&command, foreground.as_ref().map(|(class, title)| (class.as_str(), title.as_str()))) {
            Look::Again(again) => {
                // Not yet: look again in a while, a timed wait as `t`.
                script(&mut shared.gui).push_front(again);
                shared.gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(FOREGROUND_POLL_MS));
            }
            Look::OutOfTime => out_of_time(&mut shared.gui, &command, fail_fast(), fail_file().as_deref()),
            Look::Done => {}
        }
        return true;
    }
    if matches!(command.split_whitespace().next(), Some("c" | "p")) {
        let screen = screen_of(&shared);
        if shared.gui.script_mark.is_none() {
            shared.gui.script_mark = Some(screen.clone());
        }
        match screen_step(&command, &screen, shared.gui.script_mark.as_ref()) {
            Look::Again(again) => {
                script(&mut shared.gui).push_front(again);
                shared.gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(SCREEN_POLL_MS));
            }
            Look::OutOfTime => out_of_time(&mut shared.gui, &command, fail_fast(), fail_file().as_deref()),
            Look::Done => {}
        }
        return true;
    }
    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
        eprintln!("[script] {command}");
    }
    let queued = shared.gui.input.len();
    let parts: Vec<&str> = command.split_whitespace().collect();
    if matches!(parts.first().copied(), Some("d" | "rd" | "k" | "kd")) {
        step_shot(&shared);
    }
    let num = |i: usize| -> i32 {
        parts
            .get(i)
            .map(|p| {
                if let Some(h) = p.strip_prefix("0x") {
                    i32::from_str_radix(h, 16).unwrap_or(0)
                } else {
                    p.parse().unwrap_or(0)
                }
            })
            .unwrap_or(0)
    };
    let (x, y) = script_pointer(&shared.gui);
    match parts.first().copied().unwrap_or("") {
        "m" if parts.get(1).is_some_and(|p| p.starts_with('#')) => {
            let id = parts[1][1..].strip_prefix("0x").map_or_else(|| parts[1][1..].parse().ok(), |h| u32::from_str_radix(h, 16).ok());
            let top = crate::win32::kobj::with(|k| k.foreground.hwnd);
            match id.and_then(|id| control_point(&shared.gui, top, id, num(2), num(3))) {
                Some((x, y)) => {
                    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                        eprintln!("[script] {command}: at {x},{y}");
                    }
                    shared.gui.input.push_back(RawInput::Move { x, y });
                }
                None => eprintln!("[script] {command}: no such control in the foreground window {top:#x}; the script goes on"),
            }
        }
        "m" => shared.gui.input.push_back(RawInput::Move {
            x: num(1),
            y: num(2),
        }),
        "d" => shared.gui.input.push_back(RawInput::Button {
            x,
            y,
            button: 0,
            down: true,
        }),
        "u" => shared.gui.input.push_back(RawInput::Button {
            x,
            y,
            button: 0,
            down: false,
        }),
        "rd" => shared.gui.input.push_back(RawInput::Button {
            x,
            y,
            button: 1,
            down: true,
        }),
        "ru" => shared.gui.input.push_back(RawInput::Button {
            x,
            y,
            button: 1,
            down: false,
        }),
        // `mw DELTA [h]`: the wheel turned where the pointer is, 120 a
        // notch, away from the user; `h`: the horizontal one (#2955).
        "mw" => shared.gui.input.push_back(RawInput::Wheel { x, y, delta: num(1), horizontal: parts.get(2) == Some(&"h") }),
        "kd" | "ku" | "k" => {
            let vk = num(1) as u32;
            let ch = parts.get(2).and_then(|c| match c.strip_prefix('#') {
                Some(code) => code.parse::<u32>().ok(),
                None => c.chars().next().map(|c| c as u32),
            });
            if parts[0] != "ku" {
                shared
                    .gui
                    .input
                    .push_back(RawInput::Key { vk, down: true, ch, origin: None, given: None });
            }
            if parts[0] != "kd" {
                shared.gui.input.push_back(RawInput::Key {
                    vk,
                    down: false,
                    ch: None,
                    origin: None,
                    given: None,
                });
            }
        }
        // `kl SCAN HKL`: a key (set 1 scan code, no modifiers) the desktop
        // translated in the layout HKL, as it types ahead after a switch
        // (#702).
        "kl" => {
            let (scan, hkl) = (num(1) as u8, num(2) as u32);
            let layout = crate::win32::kbdlayout::of(hkl);
            let vk = layout.virtual_key(scan).unwrap_or(0);
            let ch = layout.typed(scan, crate::win32::kbdlayout::Level::default()).map(|t| t.char() as u32);
            let origin = Some(crate::win32::KeyOrigin { hkl, scan, ..Default::default() });
            shared.gui.input.push_back(RawInput::Key { vk, down: true, ch, origin, given: None });
            shared.gui.input.push_back(RawInput::Key { vk, down: false, ch: None, origin, given: None });
        }
        // `l HKL`: the user switched the keyboard layout (#505).
        "l" => {
            let hkl = num(1) as u32;
            shared.gui.input.push_back(RawInput::Layout { hkl, flags: crate::win32::kbdapi::request_flags(hkl, false), from: 0 });
        }
        "w" => shared.gui.script_wait = num(1).max(0) as u32,
        "t" => {
            shared.gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(num(1).max(0) as u64));
        }
        "s" => {
            let path = parts.get(1).map(|p| p.to_string()).unwrap_or_default();
            drop(shared);
            debug_windows(ctx);
            let screen = screen_of(&ctx.shared.borrow());
            if !path.is_empty() {
                write_ppm(&screen, &path);
            }
            // What a later `c` step compares with.
            ctx.shared.borrow_mut().gui.script_mark = Some(screen);
            return true;
        }
        "q" => {
            // End OTW itself, with every program (a headless run done).
            drop(shared);
            crate::win32::sync::log_all_waits(ctx);
            crate::win32::registry::flush();
            eprintln!("[script] quit");
            std::process::exit(0);
        }
        _ => {}
    }
    // Let the cursor follow scripted moves for button events.
    if let Some(RawInput::Move { x, y }) = shared.gui.input.back().copied() {
        shared.gui.cursor = (x, y);
    }
    // A key or button the step lets go is up for every other program from
    // here on, whenever this one takes it (#3007).
    for event in shared.gui.input.iter().skip(queued) {
        crate::win32::keystate::held::fed(event);
    }
    // The low-level hooks are asked about the step's input first (#803).
    if queued < shared.gui.input.len() && (crate::win32::llhook::any() || !shared.gui.held.is_empty()) {
        let made: Vec<RawInput> = shared.gui.input.drain(queued..).collect();
        for event in made {
            crate::win32::llhook::hold_or_push(&mut shared.gui, event, crate::win32::llhook::Info::default());
        }
    }
    true
}

/// Where the script's pointer is for a button step (`d`, `u`, `rd`,
/// `ru`): at the last pointer event it queued that the program has not
/// taken yet, else at the cursor. The cursor is where the last event the
/// program took left it, and the script runs ahead of the program (a
/// screen step is met by what a button's down drew while its up is still
/// queued): taking that up put the cursor back where the click was, and
/// the next click, read from the cursor, landed there and not where the
/// script had moved to since. ILSpy's toolbar click (`m 630 70; d; u`)
/// opened the File menu at 30, 41 again, and the script waited 300 s for
/// a search pane that never came (#492).
pub(crate) fn script_pointer(gui: &GuiState) -> (i32, i32) {
    // (Input held for the low-level hooks comes after the queue's, #803.)
    gui.held
        .iter()
        .map(|(event, _)| event)
        .rev()
        .chain(gui.input.iter().rev())
        .find_map(|event| match *event {
            RawInput::Move { x, y } | RawInput::Button { x, y, .. } | RawInput::Wheel { x, y, .. } => Some((x, y)),
            RawInput::Key { .. } | RawInput::Layout { .. } => None,
        })
        .unwrap_or(gui.cursor)
}

/// Where a scripted move to a control goes (`m #id x y`): the point x, y
/// in the child window with control id `id` of top-level window `top`
/// (of any top-level window when `top` is 0), on the screen; a visible
/// one before a hidden one. None when there is no such control. A
/// script clicks a dialog's controls wherever its font laid them out
/// (#644: IrfanView's Print Preview, in dialog units of its font).
pub(crate) fn control_point(gui: &GuiState, top: u32, id: u32, x: i32, y: i32) -> Option<(i32, i32)> {
    let control = gui
        .windows
        .iter()
        .filter(|w| w.style & WS_CHILD != 0 && w.id == id)
        .filter(|w| top == 0 || origin_in_top(gui, w.hwnd).is_some_and(|(t, _, _)| t == top))
        .min_by_key(|w| !w.visible)?;
    let rect = window_screen_rect(gui, control.hwnd);
    Some((rect.left + x, rect.top + y))
}

/// With `OTW_SHOT_STEPS` naming a directory, the screen as each scripted
/// button or key press is about to go in (what the script clicks or
/// types into), written there as `PID-NNNN.ppm` when it differs from the
/// last one written: a record of every dialog a real-program test goes
/// through, to compare before and after a change to their layout.
fn step_shot(shared: &SharedState) {
    static LAST: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
    static COUNT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    let Some(dir) = std::env::var_os("OTW_SHOT_STEPS") else {
        return;
    };
    let screen = screen_of(shared);
    let hash = screen.pixels.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &p| (h ^ u64::from(p)).wrapping_mul(0x100_0000_01b3));
    if LAST.swap(hash, core::sync::atomic::Ordering::Relaxed) == hash {
        return;
    }
    let n = COUNT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    write_ppm(&screen, &format!("{}/{}-{n:04}.ppm", dir.to_string_lossy(), shared.pid));
}

/// Write a PPM of all top-level windows composited on a teal desktop when
/// `OTW_SCREENSHOT` names a file. Used for headless verification.
pub fn dump_screenshot(ctx: &ApiContext) {
    debug_windows(ctx);
    let Ok(path) = std::env::var("OTW_SCREENSHOT") else {
        return;
    };
    write_screenshot(ctx, &path);
}

/// With `OTW_DEBUG_WINDOWS` set, prints every window, class and menu.
fn debug_windows(ctx: &ApiContext) {
    if std::env::var_os("OTW_DEBUG_WINDOWS").is_some() {
        let shared = ctx.shared.borrow();
        for w in &shared.gui.windows {
            eprintln!(
                "[window] {:#x} id={:#x} class={:?} title={:?} parent={:#x} owner={:#x} rect=({},{} {}x{}) style={:#010x} ex={:#x} visible={} min={} max={} menu={:#x} proc={:#x} update={:?}",
                w.hwnd, w.id, w.class, w.title, w.parent, w.owner, w.x, w.y, w.width, w.height, w.style, w.ex_style, w.visible, w.minimized, w.maximized, w.menu, w.wndproc, w.update.bounds()
            );
        }
        for class in &shared.gui.classes {
            eprintln!("[class] {:?} proc={:#x}", class.name, class.wndproc);
        }
        let mut menus: Vec<_> = shared.gui.menus.iter().collect();
        menus.sort_by_key(|(handle, _)| **handle);
        for (handle, menu) in menus {
            let items: Vec<String> = menu
                .items
                .iter()
                .map(|item| format!("{}#{:x}{}", String::from_utf16_lossy(&item.text), item.id, if item.submenu != 0 { format!(">{:#x}", item.submenu) } else { String::new() }))
                .collect();
            eprintln!("[menu] {handle:#x} {items:?}");
        }
    }
}

/// Composite all visible top-level windows into a PPM file.
pub fn write_screenshot(ctx: &ApiContext, path: &str) {
    write_screenshot_of(&ctx.shared.borrow(), path);
}

/// All visible top-level windows of a program composed on a teal
/// desktop, as the desktop does: each with its OpenGL or DirectComposition
/// layer (#214, #266), inside its window region (#259), and those that
/// show what is behind them blended over it (#288); what it drew on the
/// screen DC over them (#955).
pub fn screen_of(shared: &SharedState) -> Surface {
    let (w, h) = shared.gui.screen;
    let mut screen = Surface::new(w, h, 24);
    let whole = screen.bounds();
    crate::win32::gdi::screen::compose_area(shared, whole, &mut screen, false);
    screen
}

/// [`write_screenshot`] of a program's state.
pub fn write_screenshot_of(shared: &SharedState, path: &str) {
    write_ppm(&screen_of(shared), path);
}

/// A screen as a PPM file.
fn write_ppm(screen: &Surface, path: &str) {
    let (w, h) = (screen.width, screen.height);
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for &pixel in &screen.pixels {
        out.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
    }
    let _ = std::fs::write(path, out);
}
