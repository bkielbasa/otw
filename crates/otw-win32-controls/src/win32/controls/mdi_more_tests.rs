//! #1554: the MDI "More Windows..." dialog as Windows has it.
//! scripts/windows-oracle/mdi1557.c round w (windows-oracle run
//! 51663057236, Server 2022; Server 2025 the same), kept as
//! testdata/mdi1557w-windows.txt, replayed step by step: thirteen
//! children made, hidden, minimized, disabled and activated as the probe
//! did, the Window menu compared after each step; then the dialog opened
//! each time the probe opened it, its place, size, controls and list
//! compared (not its caption: OTW's is its own words), the probe's
//! choice made in it, and the activation and the Window menu it left
//! compared. Round x's Window menu with a hidden and a disabled child
//! too (testdata/mdi1557x-windows.txt, run 51664265452).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::user::mdi::*;
use super::mdi_tests::{context, program, Program};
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

const KEPT: &str = include_str!("../testdata/mdi1557w-windows.txt");
const KEPT_X: &str = include_str!("../testdata/mdi1557x-windows.txt");
const LB_GETCOUNT: u32 = 0x018B;
const LB_GETCURSEL: u32 = 0x0188;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETTEXT: u32 = 0x0189;

/// The lines the probe printed in the step `name` of `kept` (to the next
/// step), those starting with one of `starts`, without their indent.
fn kept_lines(kept: &str, name: &str, starts: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in kept.lines() {
        if let Some(step) = line.strip_prefix("step ") {
            inside = step == name;
            continue;
        }
        let text = line.trim_start();
        if inside && starts.iter().any(|s| text.starts_with(s)) {
            out.push(text.to_string());
        }
    }
    assert!(!out.is_empty(), "nothing kept for {name}");
    out
}

fn call(p: &mut Program, name: &str, args: &[u32]) -> u32 {
    let ctx = p.ctx;
    crate::win32::menu::dispatch(ctx, p, name, args, args.len()).unwrap().value
}

/// The Window menu as the probe prints it.
fn window_menu(p: &mut Program) -> Vec<String> {
    let menu = p.window_menu;
    let count = call(p, "GetMenuItemCount", &[menu]);
    let mut out = vec![format!("window menu: {count} items")];
    let buffer = p.block(&[0; 32]);
    for i in 0..count {
        call(p, "GetMenuStringA", &[menu, i, buffer, 128, 0x400]);
        let text = String::from_utf8_lossy(&read_cstr(p, buffer)).into_owned();
        let (id, state) = (call(p, "GetMenuItemID", &[menu, i]), call(p, "GetMenuState", &[menu, i, 0x400]));
        out.push(format!("{i}: id {id:04X} state {state:04X} \"{text}\""));
    }
    out
}

/// The active child, whether it is maximized and the children from the
/// top of the z-order.
fn mdi_state(p: &mut Program) -> String {
    let ctx = p.ctx;
    let client = p.client;
    let maxed = p.block(&[0]);
    let active = send(ctx, p, client, WM_MDIGETACTIVE, 0, maxed);
    let maximized = p.read_u32(maxed).unwrap();
    let order: Vec<String> = z_order_names(p);
    format!("active {} maximized {maximized} z-order: {}", p.name(active), order.join(" "))
}

fn z_order_names(p: &Program) -> Vec<String> {
    let shared = p.ctx.shared.borrow();
    let kids: Vec<u32> = shared.gui.windows.iter().rev().filter(|w| w.parent == p.client && w.style & WS_CHILD != 0).map(|w| w.hwnd).collect();
    drop(shared);
    kids.into_iter().map(|k| p.name(k)).collect()
}

/// The probe's state line without the focus.
fn without_focus(line: &str) -> String {
    let (head, rest) = line.split_once(" focus ").unwrap();
    let (_, order) = rest.split_once(" z-order:").unwrap();
    format!("{head} z-order:{order}")
}

/// The dialog's place, size and owner, its controls and its list, in the
/// probe's words (its caption, styles and the focus left out).
fn dialog_lines(p: &mut Program, dialog: u32) -> Vec<String> {
    let mut out = Vec::new();
    let (rect, (cw, ch), owner, units) = {
        let shared = p.ctx.shared.borrow();
        let w = shared.gui.window(dialog).unwrap();
        (window_screen_rect(&shared.gui, dialog), client_size(w), if w.owner != 0 { w.owner } else { w.parent }, w.dlg_base_units.unwrap_or((0, 0)))
    };
    out.push(format!("at {},{} {}x{} client {cw}x{ch} owner {} base units {}x{}", rect.left, rect.top, rect.width(), rect.height(), p.name(owner), units.0, units.1));
    let controls: Vec<(u32, String, u32, i32, i32, i32, i32, String)> = {
        let shared = p.ctx.shared.borrow();
        // (From the top of the z-order, as GetWindow(GW_CHILD) and on.)
        shared.gui.windows.iter().rev().filter(|w| w.parent == dialog && w.style & WS_CHILD != 0).map(|w| (w.hwnd, w.class.clone(), w.id, w.x, w.y, w.width, w.height, w.title.clone())).collect()
    };
    let ctx = p.ctx;
    for (hwnd, class, id, x, y, width, height, title) in controls {
        out.push(format!("class {class} id {id} at {x},{y} {width}x{height} \"{title}\""));
        if class.eq_ignore_ascii_case("ListBox") {
            let count = send(ctx, p, hwnd, LB_GETCOUNT, 0, 0);
            let selected = send(ctx, p, hwnd, LB_GETCURSEL, 0, 0) as i32;
            out.push(format!("list: count {count} cursel {selected}"));
            let buffer = p.block(&[0; 32]);
            for i in 0..count {
                send(ctx, p, hwnd, LB_GETTEXT, i, buffer);
                out.push(format!("{i}: \"{}\"", String::from_utf8_lossy(&read_cstr(p, buffer))));
            }
        }
    }
    out
}

/// The probe's lines of the dialog in the same words.
fn kept_dialog(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in kept_lines(KEPT, name, &["dialog ", "control ", "list: ", "0: data", "1: data", "2: data", "3: data", "4: data", "5: data", "6: data", "7: data", "8: data", "9: data", "10: data", "11: data"]) {
        let words: Vec<&str> = line.split(' ').collect();
        let after = |key: &str| words.iter().position(|w| *w == key).map(|i| words[i + 1]).unwrap();
        if line.starts_with("dialog ") {
            let at = after("at");
            let size = words[words.iter().position(|w| w.ends_with(')')).unwrap() + 1];
            out.push(format!("at {at} {size} client {} owner {} base units {}", after("client"), after("owner"), after("units")));
        } else if line.starts_with("control ") {
            let text = &line[line.find('"').unwrap()..];
            out.push(format!("class {} id {} at {} {} {text}", after("class"), after("id"), after("at"), words[words.iter().position(|w| *w == "at").unwrap() + 2]));
        } else if line.starts_with("list: ") {
            out.push(format!("list: count {} cursel {}", after("count"), after("cursel")));
        } else {
            let (index, rest) = line.split_once(": data 0 ").unwrap();
            out.push(format!("{index}: {rest}"));
        }
    }
    out
}

/// Make the probe's thirteen children, checking the Window menu as it
/// goes.
fn thirteen(p: &mut Program) {
    let ctx = p.ctx;
    let client = p.client;
    let cw = CW_USEDEFAULT;
    let titles = ["Delta", "alpha", "Charlie", "Bravo", "Echo", "foxtrot", "Golf", "Hotel", "India", "Juliet", "Kilo", "Lima", ""];
    for title in &titles[..9] {
        p.mdi_create(title, cw, cw, cw, cw, 0, 0);
    }
    let menu = |p: &mut Program, step: &str| assert_eq!(window_menu(p), kept_lines(KEPT, step, &["window menu", "0:", "1:", "2:", "3:", "4:", "5:", "6:", "7:", "8:", "9:", "10:", "11:", "12:"]), "{step}");
    menu(p, "nine children");
    p.mdi_create(titles[9], cw, cw, cw, cw, 0, 0);
    let j = p.children[9];
    show_window(ctx, p, j, 0);
    menu(p, "a tenth, hidden");
    show_window(ctx, p, j, 5);
    menu(p, "the tenth shown");
    show_window(ctx, p, j, 0);
    p.mdi_create(titles[10], cw, cw, cw, cw, 0, 0);
    menu(p, "the tenth hidden again, an eleventh");
    p.mdi_create(titles[11], cw, cw, cw, cw, 0, 0);
    let l = p.children[11];
    show_window(ctx, p, l, 6);
    p.mdi_create(titles[12], cw, cw, cw, cw, 0, 0);
    let (c, d) = (p.children[2], p.children[3]);
    enable_window(ctx, p, c, false);
    enable_window(ctx, p, c, true);
    send(ctx, p, client, WM_MDIACTIVATE, c, 0);
    enable_window(ctx, p, d, false);
    let step = "a twelfth, minimized, a thirteenth without a title, the third disabled, Charlie activated";
    menu(p, step);
    assert_eq!(mdi_state(p), without_focus(&kept_lines(KEPT, step, &["active "])[0]));
}

/// What the probe did in the dialog.
enum Choice {
    Select(i32, u32),
    DoubleClick(i32),
}

fn more_windows(p: &mut Program, name: &str, choice: Choice) {
    let ctx = p.ctx;
    let (frame, client) = (p.frame, p.client);
    let dialog = crate::win32::controls::mdi_more::open(ctx, p, frame, client);
    assert_ne!(dialog, 0);
    assert!(crate::win32::controls::mdi_more::is_dialog(ctx, dialog));
    assert_eq!(dialog_lines(p, dialog), kept_dialog(&format!("More Windows, {name}")), "{name}: the dialog");
    let list = crate::win32::controls::dialog_item_of(ctx, dialog, crate::win32::controls::mdi_more::LIST);
    let (select, command) = match choice {
        Choice::Select(index, button) => (index, button),
        Choice::DoubleClick(index) => (index, make_long(crate::win32::controls::mdi_more::LIST as i32, 2)),
    };
    send(ctx, p, list, LB_SETCURSEL, select as u32, 0);
    send(ctx, p, dialog, WM_COMMAND, command, 0);
    let result = ctx.shared.borrow().gui.window(dialog).and_then(|w| w.dlg_result).expect("the dialog ended");
    destroy_window(ctx, p, dialog);
    crate::win32::controls::mdi_more::finish(ctx, p, client, result);
    let step = format!("More Windows, {name}");
    assert_eq!(mdi_state(p), without_focus(&kept_lines(KEPT, &step, &["active "])[0]), "{name}: after it");
    assert_eq!(window_menu(p), kept_lines(KEPT, &step, &["window menu", "0:", "1:", "2:", "3:", "4:", "5:", "6:", "7:", "8:", "9:", "10:", "11:", "12:"]).into_iter().filter(|l| !l.contains(": data ")).collect::<Vec<_>>(), "{name}: the menu");
}

#[test]
fn the_more_windows_dialog_lists_and_activates_the_children_as_windows_does() {
    let ctx = context();
    let mut p = program(&ctx);
    let frame = p.frame;
    show_window(&ctx, &mut p, frame, 5);
    thirteen(&mut p);
    more_windows(&mut p, "index 1 and OK", Choice::Select(1, 1));
    more_windows(&mut p, "a double click on index 2", Choice::DoubleClick(2));
    more_windows(&mut p, "index 3 and Cancel", Choice::Select(3, 2));
    // (Down twice from the tenth of eleven, then Enter: the last.)
    more_windows(&mut p, "Down, Down, Enter", Choice::Select(10, 1));
    more_windows(&mut p, "Escape", Choice::Select(9, 2));
    more_windows(&mut p, "no selection and OK", Choice::Select(-1, 1));
    let client = p.client;
    let active = send(&ctx, &mut p, client, WM_MDIGETACTIVE, 0, 0);
    send(&ctx, &mut p, client, WM_MDIMAXIMIZE, active, 0);
    assert_eq!(mdi_state(&mut p), without_focus(&kept_lines(KEPT, "the active child maximized", &["active "])[0]));
    more_windows(&mut p, "maximized, index 0 and OK", Choice::Select(0, 1));
}

#[test]
fn the_dialog_is_made_from_user32s_template() {
    // (Round w's "the dialog's template": USER32's dialog 9.)
    let template = crate::win32::controls::mdi_more::template();
    let kept = kept_lines(KEPT, "the dialog's template", &["resource ", "item "]);
    assert!(kept[0].contains(&format!("style {:08X} ex {:08X} items {} at {},{} {}x{}", template.style, template.ex_style, template.items.len(), template.x, template.y, template.cx, template.cy)), "{}", kept[0]);
    assert!(kept[0].ends_with("font 8 weight 0 italic 0 charset 0 \"MS Shell Dlg\""));
    for (item, line) in template.items.iter().zip(&kept[1..]) {
        let class = match item.class.as_str() {
            "ListBox" => "#131",
            _ => "#128",
        };
        let expected = format!("id {} class {class} style {:08X} ex {:08X} at {},{} {}x{}", item.id, item.style, item.ex_style, item.x, item.y, item.cx, item.cy);
        assert!(line.contains(&expected), "{line} / {expected}");
    }
}

#[test]
fn a_hidden_child_is_listed_and_a_disabled_one_left_out_when_the_menu_is_made_again() {
    let ctx = context();
    let mut p = program(&ctx);
    let (frame, client) = (p.frame, p.client);
    show_window(&ctx, &mut p, frame, 5);
    let cw = CW_USEDEFAULT;
    for title in ["A", "B", "C", "D"] {
        p.mdi_create(title, cw, cw, cw, cw, 0, 0);
    }
    let (b, c) = (p.children[1], p.children[2]);
    show_window(&ctx, &mut p, b, 0);
    enable_window(&ctx, &mut p, c, false);
    send(&ctx, &mut p, client, WM_MDIREFRESHMENU, 0, 0);
    let starts = ["window menu", "0:", "1:", "2:", "3:", "4:", "5:"];
    let mut menu = window_menu(&mut p);
    let kept: Vec<String> = kept_lines(KEPT_X, "childB hidden, childC disabled", &starts);
    assert_eq!(menu, kept);
    send(&ctx, &mut p, client, WM_MDIACTIVATE, b, 0);
    assert!(!ctx.shared.borrow().gui.window(b).unwrap().visible, "activated, it stays hidden");
    menu = window_menu(&mut p);
    assert_eq!(menu, kept_lines(KEPT_X, "childB activated", &starts));
}
