//! `minmax1855.c` (#1855) replayed line for line against what Windows
//! printed (`testdata/minmax1855-windows.txt`: Server 2025 and 2022, x64
//! and x86 alike, run 51544999553): a window minimized from normal or
//! from maximized by each minimizing command keeps WS_VISIBLE
//! (IsWindowVisible TRUE, its child's too) and loses WS_MAXIMIZE (IsZoomed
//! FALSE) while GetWindowPlacement says WPF_RESTORETOMAXIMIZED; SW_RESTORE,
//! SW_SHOWNOACTIVATE and SC_RESTORE maximize it again, SW_SHOWNORMAL and
//! OpenIcon put it at its normal size, SW_SHOW and SW_SHOWNA leave it
//! minimized.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::windowpos_tests::{DefProgram, PROGRAM_PROC};
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::GuestWindow;
use std::fmt::Write;

const WINDOWS: &str = include_str!("../testdata/minmax1855-windows.txt");
const W: u32 = 0x1_0010;
const OTHER: u32 = 0x1_0020;
const CHILD: u32 = 0x1_0030;
const BUFFER: u32 = 0x2000;

/// The lines OTW answers otherwise, and what it answers there: after
/// SW_SHOWNORMAL or OpenIcon of a window minimized from maximized,
/// Windows' placement still says WPF_RESTORETOMAXIMIZED (`flags=2
/// show=1`), OTW's no longer does (#1890); a window minimized from
/// maximized keeps its maximized rect in OTW, Windows moves it away
/// (`atmax=0`, #1893).
fn apart(label: &str, windows: &str) -> Option<(&'static str, &'static str)> {
    if !label.starts_with("max-") {
        return None;
    }
    if label.ends_with("-shownormal") || label.ends_with("-openicon") {
        return Some(("flags=2", "flags=0"));
    }
    windows.contains(" iconic=1 ").then_some(("atmax=0", "atmax=1"))
}

fn user(ctx: &ApiContext, memory: &mut DefProgram<'_>, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
}

fn rect(memory: &mut DefProgram<'_>) -> [u32; 4] {
    core::array::from_fn(|i| memory.read_u32(BUFFER + 0x100 + i as u32 * 4).unwrap())
}

fn state(ctx: &ApiContext, m: &mut DefProgram<'_>, out: &mut String, label: &str, max: [u32; 4]) {
    let style = user(ctx, m, "GetWindowLongA", &[W, (-16i32) as u32]);
    let bit = |b: u32| u32::from(style & b != 0);
    m.write_u32(BUFFER, 44).unwrap();
    user(ctx, m, "GetWindowPlacement", &[W, BUFFER]);
    let (flags, show) = (m.read_u32(BUFFER + 4).unwrap(), m.read_u32(BUFFER + 8).unwrap());
    user(ctx, m, "GetWindowRect", &[W, BUFFER + 0x100]);
    let at_max = u32::from(rect(m) == max);
    let ask = |m: &mut DefProgram<'_>, name: &str| u32::from(user(ctx, m, name, &[W]) != 0);
    let (iconic, zoomed, visible) = (ask(m, "IsIconic"), ask(m, "IsZoomed"), ask(m, "IsWindowVisible"));
    writeln!(
        out,
        "{label} vis={} min={} max={} iconic={iconic} zoomed={zoomed} visible={visible} flags={flags} show={show} atmax={at_max}",
        bit(WS_VISIBLE),
        bit(WS_MINIMIZE),
        bit(WS_MAXIMIZE)
    )
    .unwrap();
}

#[test]
fn a_minimized_window_is_visible_and_not_zoomed_and_restores_as_on_windows() {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        let window = |hwnd: u32, x: i32| GuestWindow { hwnd, title: "w".into(), x, y: 10, width: 200, height: 100, style: 0x00CF_0000, visible: true, wndproc: PROGRAM_PROC, ..Default::default() };
        shared.gui.windows.push(window(OTHER, 300));
        shared.gui.windows.push(window(W, 10));
        shared.gui.windows.push(GuestWindow { hwnd: CHILD, parent: W, class: "STATIC".into(), style: WS_CHILD, visible: true, width: 20, height: 20, wndproc: PROGRAM_PROC, ..Default::default() });
    }
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    let (ctx, m) = (&ctx, &mut program);
    let mut out = String::new();
    user(ctx, m, "ShowWindow", &[W, 3]);
    user(ctx, m, "GetWindowRect", &[W, BUFFER + 0x100]);
    let max = rect(m);
    state(ctx, m, &mut out, "start-max", max);
    user(ctx, m, "ShowWindow", &[W, 1]);
    state(ctx, m, &mut out, "start-normal", max);
    let mins = [(6, "minimize"), (2, "showminimized"), (7, "showminnoactive"), (11, "forceminimize")];
    // (-1: OpenIcon; -2: WM_SYSCOMMAND SC_RESTORE.)
    let restores = [(9, "restore"), (1, "shownormal"), (5, "show"), (8, "showna"), (4, "shownoactivate"), (-1, "openicon"), (-2, "screstore")];
    for from in ["normal", "max"] {
        for (cmd, name) in mins {
            for (r, (restore, restore_name)) in restores.iter().enumerate() {
                user(ctx, m, "SetForegroundWindow", &[W]);
                user(ctx, m, "ShowWindow", &[W, 1]);
                if from == "max" {
                    user(ctx, m, "ShowWindow", &[W, 3]);
                }
                user(ctx, m, "ShowWindow", &[W, cmd]);
                if r == 0 {
                    let label = format!("{from}-{name}");
                    state(ctx, m, &mut out, &label, max);
                    let child = u32::from(user(ctx, m, "IsWindowVisible", &[CHILD]) != 0);
                    writeln!(out, "{label} child-visible={child}").unwrap();
                }
                match restore {
                    -1 => user(ctx, m, "OpenIcon", &[W]),
                    -2 => user(ctx, m, "SendMessageA", &[W, 0x0112, 0xF120, 0]),
                    _ => user(ctx, m, "ShowWindow", &[W, *restore as u32]),
                };
                state(ctx, m, &mut out, &format!("{from}-{name}-{restore_name}"), max);
            }
        }
    }
    for cmd in [1, 3, 6, 0] {
        user(ctx, m, "ShowWindow", &[W, cmd]);
    }
    state(ctx, m, &mut out, "max-min-hide", max);
    user(ctx, m, "ShowWindow", &[W, 5]);
    state(ctx, m, &mut out, "max-min-hide-show", max);

    let ours: Vec<&str> = out.lines().collect();
    let windows: Vec<&str> = WINDOWS.lines().collect();
    for (i, (o, w)) in ours.iter().zip(&windows).enumerate() {
        let label = w.split(' ').next().unwrap();
        if let Some((theirs, mine)) = apart(label, w) {
            assert_eq!(o.replace(mine, theirs), *w, "line {} (apart only in {theirs})", i + 1);
            assert_ne!(o, w, "line {} is answered as Windows does now: take it off `apart`", i + 1);
            continue;
        }
        assert_eq!(o, w, "line {}", i + 1);
    }
    assert_eq!(ours.len(), windows.len());
}
