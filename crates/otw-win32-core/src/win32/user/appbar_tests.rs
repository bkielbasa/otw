//! SHAppBarMessage against Windows Server 2022
//! (`scripts/windows-oracle/spi1590.c` round `appbar`, run 51343604689,
//! `testdata/spi1590-windows.txt`): the probe's calls again, one process
//! with two bars (popups), a window and a maximised window. Windows'
//! taskbar there is 40 high (its top at 728), OTW's `TASKBAR_HEIGHT`:
//! the numbers the taskbar made are taken as OTW's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::framemetrics_tests::{call, context, numbers, DATA};
use super::super::sysparams::workarea_tests::{round, set_work};
use super::*;
use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Calls, ApiContext},
};

const CALLBACK: u32 = 0x8005;
const SW: i32 = 1024;
const SH: i32 = 768;
/// Where Windows' taskbar began, and OTW's.
const WINDOWS_TOP: i32 = 728;
const OTW_TOP: i32 = SH - TASKBAR_HEIGHT;

fn abm(ctx: &ApiContext, memory: &mut Calls, message: u32, hwnd: u32, edge: u32, rect: [i32; 4], size: u32) -> (u32, [i32; 4], u32) {
    let mut bytes = Vec::new();
    for value in [size, hwnd, CALLBACK, edge] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in rect.iter().chain(&[1]) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    memory.write_bytes(DATA, &bytes).unwrap();
    let answer = crate::win32::dispatch_with_memory(ctx, memory, "SHELL32.dll", &ImportName::ByName("SHAppBarMessage".into()), &[message, DATA], 0).unwrap().value;
    let read = |memory: &mut Calls, at: u32| memory.read_u32(DATA + at).unwrap();
    (answer, [16, 20, 24, 28].map(|at| read(memory, at) as i32), read(memory, 12))
}

/// A line's numbers with Windows' taskbar's top taken as OTW's.
fn as_otw(values: Vec<i32>) -> Vec<i32> {
    values.into_iter().map(|v| if v == WINDOWS_TOP { OTW_TOP } else { v }).collect()
}

fn work_of(ctx: &ApiContext, memory: &mut Calls) -> [i32; 4] {
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[0x30, 0, DATA, 0]), 1);
    [0, 4, 8, 12].map(|o| memory.read_u32(DATA + o).unwrap() as i32)
}

/// The messages of the probe's `msgs` line: each window's callbacks
/// (wParam, lParam) and WM_SETTINGCHANGEs (wParam), in order.
fn said_messages(line: &str, names: &[&str]) -> Vec<String> {
    // (CALLBACK(1 0) and SETTINGCHANGE(0x2f 0) are two words each.)
    let joined = line.replace("CALLBACK(1 0)", "CALLBACK(1,0)").replace("SETTINGCHANGE(0x2f 0)", "SETTINGCHANGE(0x2f,0)");
    joined
        .split_whitespace()
        .filter(|word| word.split_once(':').is_some_and(|(name, what)| names.contains(&name) && (what.starts_with("CALLBACK(") || what.starts_with("SETTINGCHANGE("))))
        .map(str::to_string)
        .collect()
}

/// OTW's, as the probe prints them, from the window procedure's calls
/// since `from`.
fn shown_messages(memory: &Calls, from: usize, windows: &[(u32, &str)]) -> Vec<String> {
    let mut out = Vec::new();
    for (_, args) in &memory.calls[from..] {
        let [hwnd, message, wparam, lparam] = args[..] else { continue };
        let Some(&(_, name)) = windows.iter().find(|(h, _)| u64::from(*h) == hwnd) else { continue };
        if message == u64::from(CALLBACK) {
            out.push(format!("{name}:CALLBACK({wparam},{lparam})"));
        } else if message == 0x1A {
            out.push(format!("{name}:SETTINGCHANGE({wparam:#x},{lparam})"));
        }
    }
    out
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// #1540: every SHAppBarMessage call of the probe answers as Windows did
/// (its answer, rc and uEdge after it), the work area is the screen less
/// the taskbar and the bars placed, a maximised window is fitted to it,
/// and the other bars and every top-level window are told as on Windows.
#[test]
fn app_bars_answer_reserve_their_edges_and_tell_as_windows() {
    let (ctx, mut memory) = context();
    let lines = round("appbar");
    let line = |tag: &str| -> &'static str { lines.iter().find(|l| l.starts_with(&format!("  {tag} r="))).unwrap_or_else(|| panic!("{tag}")) };
    let made = |memory: &mut Calls, ex_style: u32, style: u32, (x, y, width, height): (i32, i32, i32, i32)| {
        let params = CreateParams { class: "ncm1538".into(), ex_style, style, x, y, width, height, title: b"w".to_vec(), ..CreateParams::default() };
        let hwnd = create_window(&ctx, memory, params);
        assert_ne!(hwnd, 0);
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().visible = true;
        hwnd
    };
    let plain = made(&mut memory, 0, 0x00CF_0000, (300, 300, 300, 200));
    let max = made(&mut memory, 0, 0x00CF_0000, (50, 50, 300, 200));
    call(&ctx, &mut memory, "ShowWindow", &[max, 3]);
    let bar0 = made(&mut memory, 0x88, WS_POPUP | WS_BORDER, (0, 0, SW, 60));
    let bar1 = made(&mut memory, 0x88, WS_POPUP | WS_BORDER, (0, 100, 80, 300));
    let windows = [(plain, "plain"), (max, "max"), (bar0, "bar0"), (bar1, "bar1")];
    let names = windows.map(|(_, name)| name);
    let full = [0, 0, SW, 60];
    // (tag, message, the bar (2: none), uEdge, rc, cbSize)
    let steps: &[(&str, u32, usize, u32, [i32; 4], u32)] = &[
        ("querypos unregistered", 2, 0, 1, full, 36),
        ("setpos unregistered", 3, 0, 1, full, 36),
        ("remove unregistered", 1, 0, 0, [0; 4], 36),
        ("new null hwnd", 0, 2, 0, [0; 4], 36),
        ("new cb 8", 0, 0, 0, [0; 4], 8),
        ("activate unregistered", 6, 0, 0, [0; 4], 36),
        ("windowposchanged unregistered", 9, 0, 0, [0; 4], 36),
        ("new", 0, 0, 0, [0; 4], 36),
        ("new again", 0, 0, 0, [0; 4], 36),
        ("querypos top", 2, 0, 1, full, 36),
        ("querypos top inset", 2, 0, 1, [100, 20, 500, 80], 36),
        ("querypos bottom", 2, 0, 3, [0, SH - 60, SW, SH], 36),
        ("querypos left", 2, 0, 0, [0, 0, 80, SH], 36),
        ("querypos right", 2, 0, 2, [SW - 80, 0, SW, SH], 36),
        ("querypos edge 7", 2, 0, 7, full, 36),
        ("setpos top", 3, 0, 1, full, 36),
        ("new 1", 0, 1, 0, [0; 4], 36),
        ("querypos 1 top", 2, 1, 1, [0, 0, SW, 40], 36),
        ("querypos 1 left", 2, 1, 0, [0, 0, 80, SH], 36),
        ("setpos 1 left", 3, 1, 0, [0, 0, 80, SH], 36),
        ("querypos 0 top again", 2, 0, 1, full, 36),
        ("activate 0", 6, 0, 0, [0; 4], 36),
        ("windowposchanged 0", 9, 0, 0, [0; 4], 36),
        ("remove 1", 1, 1, 0, [0; 4], 36),
        ("setpos 0 bottom", 3, 0, 3, [0, SH - 60, SW, SH], 36),
        ("setpos 0 right", 3, 0, 2, [SW - 50, 0, SW, SH], 36),
        ("remove 0", 1, 0, 0, [0; 4], 36),
        ("remove 0 again", 1, 0, 0, [0; 4], 36),
    ];
    for &(tag, message, bar, edge, rect, size) in steps {
        if tag == "remove 0" {
            // (A work area set over the bars stays until they move.)
            assert_eq!(set_work(&ctx, &mut memory, [0, 0, SW, 600]), 1);
            assert_eq!(work_of(&ctx, &mut memory), [0, 0, SW, 600]);
        }
        let hwnd = [bar0, bar1, 0][bar];
        let from = memory.calls.len();
        let (answer, rc, edge_after) = abm(&ctx, &mut memory, message, hwnd, edge, rect, size);
        let said = line(tag);
        let r = numbers(said.split(" r=").nth(1).unwrap().split(' ').next().unwrap())[0] as u32;
        assert_eq!(answer, r, "{tag}: the answer");
        let rc_said = as_otw(numbers(said.split(" rc=").nth(1).unwrap().split(" edge=").next().unwrap()));
        assert_eq!(rc.to_vec(), rc_said, "{tag}: rc");
        assert_eq!(edge_after, numbers(said.split(" edge=").nth(1).unwrap())[0] as u32, "{tag}: uEdge");
        if let Some(msgs) = lines.iter().find(|l| l.starts_with(&format!("  {tag} msgs:"))) {
            let otw = sorted(shown_messages(&memory, from, &windows));
            assert_eq!(otw, sorted(said_messages(msgs, &names)), "{tag}: the bars' callbacks and WM_SETTINGCHANGE");
        }
        if let Some(metrics) = lines.iter().find(|l| l.starts_with(&format!("  {tag} work="))) {
            let work = as_otw(numbers(metrics.split(" work=").nth(1).unwrap().split(" monitor=").next().unwrap()));
            assert_eq!(work_of(&ctx, &mut memory).to_vec(), work, "{tag}: the work area");
            // The maximised window fills it, with its frames.
            let w = work_of(&ctx, &mut memory);
            let placed = ctx.shared.borrow().gui.window(max).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
            assert_eq!(placed, (w[0] - 8, w[1] - 8, w[2] - w[0] + 16, w[3] - w[1] + 16), "{tag}: the maximised window");
        }
    }
    let taskbar = line("start taskbarpos");
    let (answer, rc, edge) = abm(&ctx, &mut memory, 5, 0, 0, [0; 4], 36);
    assert_eq!((answer, rc.to_vec(), edge), (1, as_otw(numbers(taskbar.split(" rc=").nth(1).unwrap().split(" state=").next().unwrap())), 3), "ABM_GETTASKBARPOS");
    assert!(taskbar.contains(" state=0 autohide0=0 autohide1=0 autohide2=0 autohide3=0"));
    assert_eq!(abm(&ctx, &mut memory, 4, 0, 0, [0; 4], 36).0, 0, "ABM_GETSTATE");
    for edge in 0..4 {
        assert_eq!(abm(&ctx, &mut memory, 7, 0, edge, [0; 4], 36).0, 0, "ABM_GETAUTOHIDEBAR");
    }
}

/// #1540: the side of a rectangle facing each bar placed before the one
/// asking is moved off it, the taskbar first; one placed after it is not
/// looked at.
#[test]
fn a_bar_is_kept_off_the_bars_before_it() {
    let bar = |hwnd: u32, edge: u32, rect: Option<Rect>| AppBar { hwnd, pid: 1, callback: CALLBACK, edge, rect };
    let bars = [bar(1, 1, Some(Rect::new(0, 0, SW, 60))), bar(2, 0, Some(Rect::new(0, 60, 80, OTW_TOP))), bar(3, 2, None)];
    let screen = (SW, SH);
    assert_eq!(query_pos(&bars, 0, 1, Rect::new(0, 0, SW, 60), screen), Rect::new(0, 0, SW, 60));
    assert_eq!(query_pos(&bars, 2, 2, Rect::new(SW - 50, 0, SW, SH), screen), Rect::new(SW - 50, 60, SW, OTW_TOP));
    assert_eq!(query_pos(&bars, 2, 1, Rect::new(0, 0, SW, 30), screen), Rect::new(80, 60, SW, 30), "upside down, as Windows leaves it");
    assert_eq!(bars_work_area(&bars, screen), Some(Rect::new(80, 60, SW, OTW_TOP)));
    assert_eq!(bars_work_area(&bars[2..], screen), None, "no bar placed");
}

/// #1540: a display change drops a work area a program set (Windows
/// Server 2022 and 2025, round `display`: 0 0 1024 668 set, then at 800 x
/// 600 the screen less the taskbar, and so back at 1024 x 768).
#[test]
fn a_display_change_drops_a_work_area_set() {
    let (ctx, mut memory) = context();
    let lines = round("display");
    let set = lines.iter().find(|l| l.starts_with("== display set ")).unwrap();
    let rect: [i32; 4] = numbers(set.split(" set ").nth(1).unwrap().split(" r=").next().unwrap()).try_into().unwrap();
    assert_eq!(set_work(&ctx, &mut memory, rect), 1);
    assert_eq!(work_of(&ctx, &mut memory), rect);
    let changed = lines.iter().find(|l| l.starts_with("  changed work=")).unwrap();
    let windows_taskbar = 600 - numbers(changed.split(" work=").nth(1).unwrap())[3];
    assert!(windows_taskbar > 0);
    screen_changed(&mut ctx.shared.borrow_mut().gui, 800, 600);
    assert_eq!(work_of(&ctx, &mut memory), [0, 0, 800, 600 - TASKBAR_HEIGHT], "the screen less the taskbar");
    screen_changed(&mut ctx.shared.borrow_mut().gui, 1024, 768);
    assert_eq!(work_of(&ctx, &mut memory), [0, 0, 1024, 768 - TASKBAR_HEIGHT]);
    // 48 high as Windows 11's at 96 DPI (#1816): the work area a program
    // asks for is the one it gets there.
    assert_eq!(work_of(&ctx, &mut memory), [0, 0, 1024, 720]);
}
