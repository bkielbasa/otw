//! #1583: what SystemParametersInfo keeps is the session's, as Windows
//! Server 2025 had it with two processes (`scripts/windows-oracle/ncm1538.c`
//! round r1583, kept as `testdata/ncm1583-windows.txt`): A sets, B (with a
//! main window, a tool window and a maximised one) reads and looks for
//! messages, C starts after the set.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::framemetrics_tests::{call, context, make, numbers, shown, windows_shown, DATA};
mod user_test_env {
    #![allow(unused_imports)]
    pub use crate::kernel::pe::ImportName;
    pub use crate::win32::gdi::{read_rect, sys_color, DcTarget, SYSBRUSH_BASE};
    pub use crate::win32::gfx::{Rect, Region, Rgb, Surface, Target};
    pub use crate::win32::user::*;
    pub use crate::win32::{caret, read_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState};
}
#[allow(unused_imports)]
use user_test_env::*;
use crate::win32::{nt6::testing::Calls, ApiContext};

const ORACLE: &str = include_str!("../testdata/ncm1583-windows.txt");
const SPI_GETNONCLIENTMETRICS: u32 = 0x29;
const SPI_GETWORKAREA: u32 = 0x30;
const SPI_SETWORKAREA: u32 = 0x2F;
const SPI_SETNONCLIENTMETRICS: u32 = 0x2A;
const SPI_GETWHEELSCROLLLINES: u32 = 0x68;
const SPI_SETWHEELSCROLLLINES: u32 = 0x69;
const SW_SHOWMAXIMIZED: u32 = 3;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

/// The probe's rounds: Server 2025 with B not looking at its queue while
/// it waited, and Server 2022 with B looking (`pump`).
const WAITING: usize = 0;
const PUMPING: usize = 1;

fn round(n: usize) -> &'static str {
    ORACLE.split("\n-- pump").nth(n).unwrap()
}

/// The lines of step `tag` of the first round.
fn step(tag: &str) -> Vec<&'static str> {
    step_of(WAITING, tag)
}

fn step_of(n: usize, tag: &str) -> Vec<&'static str> {
    let heading = format!("== {tag} fWinIni");
    round(n).lines().skip_while(|l| !l.starts_with(&heading)).skip(1).take_while(|l| !l.starts_with("==")).collect()
}

/// The runner's work area in round `n`.
fn runner(n: usize) -> [i32; 4] {
    let first = round(n).lines().find(|l| l.starts_with("== r1583 work")).unwrap();
    numbers(first)[1..5].try_into().unwrap()
}

fn line(lines: &[&'static str], prefix: &str) -> &'static str {
    lines.iter().find(|l| l.trim_start().starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"))
}

fn value(line: &str, key: &str) -> Vec<i32> {
    let rest = line.split_once(&format!(" {key}=")).unwrap_or_else(|| panic!("{key} in {line}")).1;
    numbers(rest.split('=').next().unwrap())
}

/// What a process's GETs answer, the parts of the probe's values line
/// OTW keeps: the sizes in SPI_GETNONCLIENTMETRICS, the work area, the
/// wheel's lines, and the system metrics the frame makes.
fn values(ctx: &ApiContext, memory: &mut Calls) -> String {
    memory.write_u32(DATA, 344).unwrap();
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[SPI_GETNONCLIENTMETRICS, 344, DATA, 0]), 1);
    let at = |memory: &mut Calls, offset: u32| memory.read_u32(DATA + offset).unwrap() as i32;
    let ncm = [4, 8, 12, 16, 20, 152, 156, 340].map(|o| at(&mut *memory, o));
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[SPI_GETWORKAREA, 0, DATA, 0]), 1);
    let work = [0, 4, 8, 12].map(|o| at(&mut *memory, o));
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[SPI_GETWHEELSCROLLLINES, 0, DATA, 0]), 1);
    let wheel = at(&mut *memory, 0);
    // (SM_CXMAXIMIZED, SM_CYMAXIMIZED and SM_CYFULLSCREEN follow the work
    // area, #1590.)
    let sm = [4, 32, 2, 15, 30, 61, 62, 17].map(|i| call(ctx, memory, "GetSystemMetrics", &[i]) as i32);
    format!("{ncm:?} {work:?} {wheel} {sm:?}")
}

/// The same parts of the probe's values line.
fn values_said(line: &str) -> String {
    let ncm = [value(line, "border"), value(line, "scroll"), value(line, "caption"), value(line, "menu"), value(line, "padded")].concat();
    let ncm: [i32; 8] = ncm.try_into().unwrap();
    let work: [i32; 4] = value(line, "work").try_into().unwrap();
    let wheel = value(line, "wheel")[0];
    let sm = ["cycaption", "cxframe", "cxvscroll", "cymenu", "cxsize", "cxmaximized", "cymaximized", "cyfullscreen"].map(|k| value(line, k)[0]);
    format!("{ncm:?} {work:?} {wheel} {sm:?}")
}

/// SPI_SETNONCLIENTMETRICS (A) of OTW's own metrics with the probe's
/// changed sizes (or its own, `changed` false).
fn set_metrics(ctx: &ApiContext, memory: &mut Calls, changed: bool, flags: u32) {
    let own = ApiContext::default();
    let mut ansi = nonclient_metrics(&own.shared.borrow().gui);
    if changed {
        for (at, value) in [(4usize, 3i32), (8, 20), (12, 21), (16, 30), (20, 25), (84, 18), (88, 19), (152, 20), (156, 21), (340, 2)] {
            ansi[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    memory.write_bytes(DATA, &ansi).unwrap();
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[SPI_SETNONCLIENTMETRICS, 344, DATA, flags]), 1);
}

fn set_work_area(ctx: &ApiContext, memory: &mut Calls, rect: [i32; 4], flags: u32) {
    for (i, v) in rect.iter().enumerate() {
        memory.write_u32(DATA + 4 * i as u32, *v as u32).unwrap();
    }
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[SPI_SETWORKAREA, 0, DATA, flags]), 1);
}

/// A window maximised as the probe's (WS_OVERLAPPEDWINDOW, then
/// SW_SHOWMAXIMIZED).
fn make_max(ctx: &ApiContext, memory: &mut Calls) -> u32 {
    let params = CreateParams { class: "ncm1538".into(), style: WS_OVERLAPPEDWINDOW, x: 150, y: 150, width: 300, height: 200, title: b"m".to_vec(), ..CreateParams::default() };
    let hwnd = create_window(ctx, memory, params);
    assert_ne!(hwnd, 0);
    call(ctx, memory, "ShowWindow", &[hwnd, SW_SHOWMAXIMIZED]);
    hwnd
}

/// A window's rectangle and client area as the probe prints them.
fn placed(ctx: &ApiContext, memory: &mut Calls, hwnd: u32) -> String {
    shown(ctx, memory, hwnd).split(" menubar=").next().unwrap().split(" vscroll=").next().unwrap().to_string()
}

fn placed_said(line: &str) -> String {
    windows_shown(line).split(" menubar=").next().unwrap().split(" vscroll=").next().unwrap().to_string()
}

/// The two processes: A (no windows) and B with the probe's windows
/// (main, tool, its child, and a maximised one), the runner's work area
/// set first.
fn two_processes() -> ((ApiContext, Calls), (ApiContext, Calls), [u32; 4]) {
    two_processes_of(WAITING)
}

fn two_processes_of(n: usize) -> ((ApiContext, Calls), (ApiContext, Calls), [u32; 4]) {
    let (a, mut am) = context();
    let (b, mut bm) = context();
    set_work_area(&a, &mut am, runner(n), 0);
    let [main, tool, kid] = make(&b, &mut bm);
    let max = make_max(&b, &mut bm);
    ((a, am), (b, bm), [main, tool, kid, max])
}

/// B's windows as the probe printed them in `phase` ("pre", "post").
fn assert_b_windows(b: &ApiContext, memory: &mut Calls, lines: &[&'static str], phase: &str, windows: &[u32; 4], tag: &str) {
    for (hwnd, name) in [(windows[0], "main"), (windows[1], "tool"), (windows[3], "max")] {
        let said = line(lines, &format!("B {phase} {name} "));
        assert_eq!(placed(b, memory, hwnd), placed_said(said), "{tag}: B's {name} {phase}");
    }
}

/// #1583: a SET in one process is what another's GETs answer at once,
/// before it looks for messages: the nonclient metrics (and the system
/// metrics they make), the work area and the wheel's lines, each set
/// back too.
#[test]
fn another_process_reads_what_one_set_at_once() {
    let ((a, mut am), (b, mut bm), _) = two_processes();
    let first = round(WAITING).lines().collect::<Vec<_>>();
    assert_eq!(values(&b, &mut bm), values_said(line(&first, "B pre ncm")), "before any SET");
    let runner = runner(WAITING);
    let mut sets: Vec<(&str, Box<dyn Fn(&ApiContext, &mut Calls)>)> = vec![
        ("ncm changed", Box::new(|a, m| set_metrics(a, m, true, 0))),
        ("ncm restored", Box::new(|a, m| set_metrics(a, m, false, 0))),
        ("work smaller", Box::new(move |a, m| set_work_area(a, m, [runner[0] + 10, runner[1], runner[2], runner[3] - 40], 0))),
        ("work back", Box::new(move |a, m| set_work_area(a, m, runner, 0))),
        ("wheel 7", Box::new(|a, m| assert_eq!(call(a, m, "SystemParametersInfoA", &[SPI_SETWHEELSCROLLLINES, 7, 0, 0]), 1))),
    ];
    for (tag, set) in sets.drain(..) {
        set(&a, &mut am);
        let lines = step(tag);
        assert_eq!(values(&a, &mut am), values_said(line(&lines, "A ncm")), "{tag}: A");
        assert_eq!(values(&b, &mut bm), values_said(line(&lines, "B pre ncm")), "{tag}: B before it looks");
    }
}

/// #1583: another process's windows keep their places until it looks
/// for messages, then take the new frame sizes as the caller's do (a
/// captioned or sizing one keeps its client area, a maximised one its
/// place, its client area smaller), and back again.
#[test]
fn another_processs_windows_take_the_new_frame_when_it_looks_for_messages() {
    for n in [WAITING, PUMPING] {
        let ((a, mut am), (b, mut bm), windows) = two_processes_of(n);
        let steps = [("ncm changed", true, 0), ("ncm restored", false, 0), ("ncm changed told", true, 3), ("ncm restored told", false, 3)];
        for (tag, changed, flags) in steps {
            set_metrics(&a, &mut am, changed, flags);
            let lines = step_of(n, tag);
            let tag = format!("round {n} {tag}");
            let tag = tag.as_str();
            // (Server 2022's B had looked at its queue already.)
            if n == PUMPING {
                deliver_sent(&b, &mut bm);
            }
            assert_b_windows(&b, &mut bm, &lines, "pre", &windows, tag);
            deliver_sent(&b, &mut bm);
            assert_b_windows(&b, &mut bm, &lines, "post", &windows, tag);
            // (Once: looking again moves nothing.)
            deliver_sent(&b, &mut bm);
            assert_b_windows(&b, &mut bm, &lines, "post", &windows, tag);
            let made = make_max(&b, &mut bm);
            assert_eq!(placed(&b, &mut bm, made), placed_said(line(&lines, "B post made max")), "{tag}: a window B maximises then");
            b.shared.borrow_mut().gui.windows.retain(|w| w.hwnd != made);
        }
    }
}

/// #1583: a process started after a SET starts with the session's
/// values, and its windows with the session's frame sizes.
#[test]
fn a_process_started_after_a_set_starts_with_it() {
    let ((a, mut am), _, _) = two_processes();
    set_metrics(&a, &mut am, true, 0);
    let lines = step("ncm changed told");
    let (c, mut cm) = context();
    assert_eq!(values(&c, &mut cm), values_said(line(&lines, "C ncm")));
    let [main, ..] = make(&c, &mut cm);
    assert_eq!(shown(&c, &mut cm, main), windows_shown(line(&lines, "C main")), "C's main window");
    let max = make_max(&c, &mut cm);
    assert_eq!(placed(&c, &mut cm, max), placed_said(line(&lines, "C max")), "C's maximised window");
}

/// #1583: another process's maximised window stays where it was when
/// the work area changes (a window it maximises afterwards takes the new
/// one), as its other windows do.
#[test]
fn another_processs_maximised_window_stays_when_the_work_area_changes() {
    for n in [WAITING, PUMPING] {
        let ((a, mut am), (b, mut bm), windows) = two_processes_of(n);
        let runner = runner(n);
        let smaller = [runner[0] + 10, runner[1], runner[2], runner[3] - 40];
        // (Told: Server 2025's shell put its own work area back, so the
        // told ones are Server 2022's, whose B looked at its queue.)
        let mut steps = vec![("work smaller", smaller, 0), ("work back", runner, 0)];
        if n == PUMPING {
            steps.push(("work other told", [runner[0] + 20, runner[1] + 30, runner[2], runner[3] - 60], 3));
            steps.push(("work back told", runner, 3));
        }
        for (tag, rect, flags) in steps {
            set_work_area(&a, &mut am, rect, flags);
            let lines = step_of(n, tag);
            let tag = format!("round {n} {tag}");
            let tag = tag.as_str();
            assert_b_windows(&b, &mut bm, &lines, "pre", &windows, tag);
            deliver_sent(&b, &mut bm);
            assert_b_windows(&b, &mut bm, &lines, "post", &windows, tag);
            let made = make_max(&b, &mut bm);
            assert_eq!(placed(&b, &mut bm, made), placed_said(line(&lines, "B post made max")), "{tag}: a window B maximises then");
            b.shared.borrow_mut().gui.windows.retain(|w| w.hwnd != made);
        }
    }
}

/// #1583: one process alone: its SETs are what it reads, nothing waits
/// to be placed again when it looks for messages, and with nothing set
/// nobody's values move.
#[test]
fn one_process_alone_is_as_it_was() {
    let (a, mut am) = context();
    let before = values(&a, &mut am);
    let (c, mut cm) = context();
    assert_eq!(values(&c, &mut cm), before, "nothing set: another process's are the same");
    let [main, ..] = make(&a, &mut am);
    let shown_before = shown(&a, &mut am, main);
    set_metrics(&a, &mut am, false, 0);
    deliver_sent(&a, &mut am);
    assert_eq!(shown(&a, &mut am, main), shown_before, "Windows' own sizes again: nothing moved");
    assert_eq!(values(&a, &mut am), before);
}
