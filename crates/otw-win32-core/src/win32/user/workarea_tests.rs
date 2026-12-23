//! What follows the work area, against Windows Server 2022
//! (`scripts/windows-oracle/spi1590.c` round `wa`, run 51343604689, kept as
//! `testdata/spi1590-windows.txt`): a screen of 1024 x 768 whose work
//! area SPI_SETWORKAREA makes the runner's (0 0 1024 728), 0 0 1024 500,
//! 200 100 924 600 and 0 0 512 768.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::framemetrics_tests::{call, context, numbers, DATA};
use super::*;
use crate::win32::{nt6::testing::Calls, ApiContext};

pub(in crate::win32::user) const ORACLE: &str = include_str!("../testdata/spi1590-windows.txt");

/// The lines of the probe's round `name` ("wa", "appbar", "display").
pub(in crate::win32::user) fn round(name: &str) -> Vec<&'static str> {
    let heading = format!("== spi1590 {name} ");
    ORACLE.lines().skip_while(|l| !l.starts_with(&heading)).skip(1).take_while(|l| !l.starts_with("== spi1590 ") && !l.starts_with('#')).collect()
}

pub(in crate::win32::user) fn set_work(ctx: &ApiContext, memory: &mut Calls, rect: [i32; 4]) -> u32 {
    for (i, v) in rect.iter().enumerate() {
        memory.write_u32(DATA + 4 * i as u32, *v as u32).unwrap();
    }
    call(ctx, memory, "SystemParametersInfoA", &[0x2F, 0, DATA, 0])
}

/// A metrics line's work area and its system metrics (index, value).
pub(in crate::win32::user) fn said(line: &str) -> ([i32; 4], Vec<(u32, i32)>) {
    let work = numbers(line.split(" work=").nth(1).unwrap().split(" monitor=").next().unwrap()).try_into().unwrap();
    let metrics = line.split(" sm ").nth(1).unwrap().split(' ').map(|pair| {
        let (index, value) = pair.split_once('=').unwrap();
        (index.parse().unwrap(), value.parse().unwrap())
    });
    (work, metrics.collect())
}

/// OTW's SPI_GETWORKAREA, GetMonitorInfo's rcWork and the metrics a
/// metrics line names, as it prints them.
pub(in crate::win32::user) fn shown(ctx: &ApiContext, memory: &mut Calls, line: &str) -> ([i32; 4], Vec<(u32, i32)>) {
    let read = |memory: &mut Calls| [0, 4, 8, 12].map(|o| memory.read_u32(DATA + o).unwrap() as i32);
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[0x30, 0, DATA, 0]), 1);
    let work = read(memory);
    memory.write_u32(DATA, 40).unwrap();
    assert_eq!(call(ctx, memory, "GetMonitorInfoA", &[0x0001_0001, DATA]), 1);
    let rc = [20, 24, 28, 32].map(|o| memory.read_u32(DATA + o).unwrap() as i32);
    let monitor = [4, 8, 12, 16].map(|o| memory.read_u32(DATA + o).unwrap() as i32);
    assert_eq!(rc, work, "GetMonitorInfo's rcWork: {line}");
    assert_eq!(monitor, [0, 0, 1024, 768], "GetMonitorInfo's rcMonitor: {line}");
    let metrics = said(line).1.iter().map(|&(index, _)| (index, call(ctx, memory, "GetSystemMetrics", &[index]) as i32)).collect();
    (work, metrics)
}

/// #1590: SM_CXFULLSCREEN and SM_CYFULLSCREEN (the work area, less
/// SM_CYCAPTION up it), SM_CXMAXIMIZED and SM_CYMAXIMIZED (the work area
/// and two frames) follow the work area a program set; the screen's
/// metrics and the track sizes do not.
#[test]
fn the_full_screen_and_maximized_metrics_follow_the_work_area() {
    let (ctx, mut memory) = context();
    let lines = round("wa");
    let mut count = 0;
    for (i, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix("== ").filter(|l| l.contains(" set ")) else { continue };
        let rect: [i32; 4] = numbers(rest.split(" set ").nth(1).unwrap().split(" r=").next().unwrap()).try_into().unwrap();
        assert_eq!(set_work(&ctx, &mut memory, rect), 1, "{line}");
        let metrics = lines[i + 1..].iter().find(|l| l.starts_with("  set work=")).unwrap();
        assert_eq!(shown(&ctx, &mut memory, metrics), said(metrics), "{line}");
        count += 1;
    }
    // (The runner's own, before and after.)
    for tag in ["  pre work=", "  back work="] {
        let line = lines.iter().find(|l| l.starts_with(tag)).unwrap();
        assert_eq!(set_work(&ctx, &mut memory, said(line).0), 1);
        assert_eq!(shown(&ctx, &mut memory, line), said(line), "{tag}");
    }
    assert_eq!(count, 3);
}

/// #1540: a CW_USEDEFAULT window is three quarters of the work area's
/// width and three quarters of its height less 28, placed from the work
/// area's corner, as Windows makes it in each work area of the probe
/// (768 x 525 of 1024 x 728; 543 x 354 of 200 100 924 600). (Where in it
/// is OTW's own cascade.)
#[test]
fn a_default_window_takes_three_quarters_of_the_work_area() {
    let (ctx, mut memory) = context();
    let lines = round("wa");
    let first = ORACLE.lines().find(|l| l.starts_with("== spi1590 wa ")).unwrap();
    let mut work: [i32; 4] = numbers(first.split(" work ").nth(1).unwrap()).try_into().unwrap();
    let mut count = 0;
    for line in &lines {
        if let Some(rest) = line.strip_prefix("== ").filter(|l| l.contains(" set ")) {
            work = numbers(rest.split(" set ").nth(1).unwrap().split(" r=").next().unwrap()).try_into().unwrap();
        }
        let Some(rest) = line.strip_prefix("  pre default rect=").or_else(|| line.strip_prefix("  set default rect=")) else { continue };
        let said = numbers(rest);
        assert_eq!(set_work(&ctx, &mut memory, work), 1);
        let params = CreateParams { class: "ncm1538".into(), style: 0x00CF_0000, x: CW_USEDEFAULT, y: CW_USEDEFAULT, width: CW_USEDEFAULT, height: CW_USEDEFAULT, title: b"d".to_vec(), ..CreateParams::default() };
        let hwnd = create_window(&ctx, &mut memory, params);
        let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
        assert_eq!((window.2, window.3), (said[2], said[3]), "{line} in {work:?}");
        assert!(window.0 >= work[0] && window.1 >= work[1] && said[0] >= work[0] && said[1] >= work[1], "{line}: from the work area's corner, {window:?}");
        ctx.shared.borrow_mut().gui.windows.retain(|w| w.hwnd != hwnd);
        count += 1;
    }
    assert_eq!(count, 4);
}
