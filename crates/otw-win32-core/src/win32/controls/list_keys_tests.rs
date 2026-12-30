//! Characters and keys in list boxes and drop-down lists against Windows'
//! (#2953): every step of `testdata/lbchar2953-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::combo_tests::{combo, context, program, Program};
use super::list_box::{lb_rows_shown, list_item};
use super::*;

const KEPT: &str = include_str!("testdata/lbchar2953-windows.txt");

/// The probe's items as they were added, and as Windows sorted them.
const ITEMS: [&str; 16] = ["cherry", "apple", "banana", "alpha", "Beta", "apricot", "beta two", "1 one", "delta", "date", " space", "łata", "Bert", "fig", "grape", "kiwi"];
const SORTED: [&str; 16] = [" space", "1 one", "alpha", "apple", "apricot", "banana", "Bert", "Beta", "beta two", "cherry", "date", "delta", "fig", "grape", "kiwi", "łata"];

/// The control of a round, (the window typed in, its list), `start`
/// selected and five rows shown.
fn control(program: &mut Program<'_>, name: &str, style: u32, start: i32) -> (u32, u32) {
    let ctx = program.ctx;
    let parent = ctx.shared.borrow().gui.active_hwnd;
    let (hwnd, list) = if name.starts_with("list") {
        let params = CreateParams { class: "ListBox".into(), style: WS_CHILD | WS_VISIBLE | style, width: 160, height: 84, parent, menu: 40, wide: true, ..Default::default() };
        let hwnd = user::create_window(ctx, program, params);
        (hwnd, hwnd)
    } else {
        let (hwnd, _, list) = combo(program, style);
        (hwnd, list)
    };
    let items = if name.contains("sorted") { SORTED } else { ITEMS };
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
        w.control.items = items.iter().map(|text| list_item(text.encode_utf16().collect(), 0)).collect();
    }
    if name.ends_with("dropped") {
        send(ctx, program, hwnd, 0x014F, 1, 0); // CB_SHOWDROPDOWN
    }
    for height in 20..200 {
        let mut shared = ctx.shared.borrow_mut();
        let w = shared.gui.window_mut(list).unwrap();
        w.height = height;
        if lb_rows_shown(w) == 5 {
            break;
        }
    }
    let several = style & 0x808 != 0 && hwnd == list;
    if !several {
        send(ctx, program, list, 0x0186, start as u32, 0); // LB_SETCURSEL
    }
    program.log.clear();
    (hwnd, list)
}

/// "SELECTED/TOP" and what the parent heard, as the kept lines have it.
fn state(program: &mut Program<'_>, hwnd: u32, list: u32) -> String {
    let heard: String = program
        .log
        .drain(..)
        .filter_map(|line| match line.strip_prefix("the window: WM_COMMAND id 40 code ")? {
            "1" => Some('!'),
            "9" => Some('+'),
            _ => None,
        })
        .collect();
    let shared = program.ctx.shared.borrow();
    let w = shared.gui.window(list).unwrap();
    let selected = if hwnd == list && list_box::lb_multi(w) { list_box::lb_caret(w) } else { w.control.selected };
    format!("{selected}/{}{heard}", w.control.top)
}

#[test]
fn typing_and_the_keys_go_where_they_go_on_windows() {
    let mut lines = KEPT.lines().filter(|l| !l.starts_with('#')).peekable();
    let (mut steps, mut rounds) = (0, 0);
    while let Some(line) = lines.next() {
        let words: Vec<&str> = line.split(' ').collect();
        let (name, style) = (words[1], u32::from_str_radix(words[3], 16).unwrap());
        let ctx = context();
        let mut program = program(&ctx);
        let round: Vec<&str> = lines.by_ref().take(2).flat_map(|l| l.split_whitespace()).collect();
        let start = round[0].strip_prefix("start=").unwrap().split('/').next().unwrap().parse().unwrap();
        let (hwnd, list) = control(&mut program, name, style, start);
        let mut now = 100_000;
        for (at, step) in round[1..].iter().enumerate() {
            let Some((what, expected)) = step.split_once('=') else {
                now += 3000;
                continue;
            };
            let code = u32::from_str_radix(&what[1..], 16).unwrap();
            now += 10;
            match (what.starts_with('k'), hwnd == list) {
                (true, _) => {
                    send(&ctx, &mut program, hwnd, WM_KEYDOWN, code, 1);
                }
                (false, true) => list_keys::list_char(&ctx, &mut program, hwnd, code as u16, now),
                (false, false) => combo::combo_char(&ctx, &mut program, hwnd, code as u16, now),
            }
            assert_eq!(state(&mut program, hwnd, list), expected, "{name}, step {at} {step}");
            steps += 1;
        }
        rounds += 1;
    }
    assert_eq!((rounds, steps), (10, 360));
}

/// What LBS_MULTIPLESEL's characters select: nothing; LBS_EXTENDEDSEL's:
/// the item alone.
#[test]
fn a_character_selects_only_where_one_click_would() {
    let ctx = context();
    let mut program = program(&ctx);
    for (name, style, marked) in [("list-multiple", 9, vec![]), ("list-extended", 0x801, vec![2])] {
        let (hwnd, _) = control(&mut program, name, style, 0);
        list_keys::list_char(&ctx, &mut program, hwnd, 'b' as u16, 1);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().control.marked, marked, "{name}");
    }
}

/// WM_CHAR itself, as the keyboard sends it: LibreOffice's file types.
#[test]
fn a_letter_typed_in_a_drop_down_list_chooses_its_first_item() {
    let ctx = context();
    let mut program = program(&ctx);
    let (hwnd, list) = control(&mut program, "droplist", 3, 0);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
        w.control.items = ["ODF Text", "Word new", "Word old"].iter().map(|t| list_item(t.encode_utf16().collect(), 0)).collect();
    }
    send(&ctx, &mut program, hwnd, WM_CHAR, 'w' as u32, 1);
    assert_eq!(state(&mut program, hwnd, list), "1/0+!");
    send(&ctx, &mut program, hwnd, WM_CHAR, 'w' as u32, 1);
    assert_eq!(state(&mut program, hwnd, list), "2/0+!");
}
