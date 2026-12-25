//! Version 6's undocumented notification, code -189, a list sends after a
//! click, replayed from Windows (#1525; lv1066.c round lv1525, run
//! 51737761038, Windows Server 2025, built 32- and 64-bit).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_row_clicks::{act, place_line, start, told_by_otw, told_of};
use super::*;

/// A notification as compared: Windows' line (None: not compared), with
/// the probe's code -189 line "code -189 header H kind K" as "N189 K"
/// (H is the header's size in the file's program).
fn told_189(line: &str) -> Option<String> {
    if let Some(rest) = line.strip_prefix("code -189 header ") {
        let w: Vec<&str> = rest.split_whitespace().collect();
        return Some(format!("N189 {}", w[2]));
    }
    // (The probe's own lines: the parent's answer, the Ctrl key.)
    if line.starts_with("answers") || line.starts_with("LVN_KEYDOWN") {
        return None;
    }
    // (The selection's every change as one: its details are other
    // rounds'.)
    told_of(line).map(|t| if t.starts_with("ING") || t.starts_with("ED") { "SEL".to_string() } else { t })
}

/// What OTW's list told, in the same words.
fn told_ours(program: &mut Program) -> Vec<String> {
    told_by_otw(program).into_iter().map(|t| if t.starts_with("ING") || t.starts_with("ED") { "SEL".to_string() } else { t }).collect()
}

/// A click with the key of `keys` (MK_CONTROL or MK_SHIFT) held.
fn keyed_click(ctx: &ApiContext, program: &mut Program, lv: u32, keys: u32, (x, y): (i32, i32)) {
    let vk = if keys == MK_CONTROL { 0x11 } else { 0x10 };
    ctx.shared.borrow_mut().gui.keys[vk] = 0x80;
    listview_proc(ctx, program, lv, 0x0201, 1 | keys, at(x, y));
    listview_proc(ctx, program, lv, 0x0202, keys, at(x, y));
    ctx.shared.borrow_mut().gui.keys[vk] = 0;
}

/// The step's item: "1Sc" item 1, "x10c" item 1.
fn item_of(step: &str) -> u32 {
    step.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1)
}

/// What a replay compared: what differed, the actions, Windows' -189.
struct Replayed {
    wrong: Vec<String>,
    actions: usize,
    sent: usize,
}

/// Replays `oracle` (a lv1525 file) in a list of `ptr_size`, the parent
/// answering code -189 as the run's N (1) and M (-1) say; the sequence of
/// each action, with the selection's changes as one marker, against
/// Windows'.
fn replay(oracle: &str, v6: bool, ptr_size: u32) -> Replayed {
    let (ctx, mut program, first) = program_list(ptr_size, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    user::destroy_window(&ctx, program, first);
    let mut done = Replayed { wrong: Vec::new(), actions: 0, sent: 0 };
    let (mut lv, mut name) = (0, String::new());
    let mut pending: Option<(String, Vec<String>, Vec<String>)> = None;
    let finish = |pending: &mut Option<(String, Vec<String>, Vec<String>)>, name: &str, done: &mut Replayed| {
        if let Some((step, mut theirs, mut ours)) = pending.take() {
            ours.dedup_by(|a, b| a == "SEL" && b == "SEL");
            theirs.dedup_by(|a, b| a == "SEL" && b == "SEL");
            if ours != theirs {
                done.wrong.push(format!("version 6 {v6}, {ptr_size}-bit, {name}: {step}: told {ours:?} for {theirs:?}"));
            }
            done.actions += 1;
            done.sent += theirs.iter().filter(|t| t.starts_with("N189")).count();
        }
    };
    for line in oracle.lines() {
        if let Some(run) = line.strip_prefix("lv1525: ") {
            finish(&mut pending, &name, &mut done);
            if run.starts_with("double-click") {
                continue;
            }
            if lv != 0 {
                user::destroy_window(&ctx, program, lv);
            }
            name = run.to_string();
            lv = start(&ctx, program, run);
            program.answers.clear();
            if run.contains('N') {
                program.answers.insert(-189, 1);
            }
            if run.contains('M') {
                program.answers.insert(-189, u32::MAX);
            }
            continue;
        }
        if lv == 0 {
            continue;
        }
        if let Some(told_line) = line.strip_prefix("    ") {
            if let Some((_, theirs, _)) = pending.as_mut() {
                if let Some(t) = told_189(told_line) {
                    theirs.push(t);
                }
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("  ") else { continue };
        let Some((step, point, _, _)) = place_line(rest) else { continue };
        finish(&mut pending, &name, &mut done);
        let action = step.chars().last().unwrap();
        if action == 'k' || point.0 < 0 {
            // (Space: no notification of code -189, not replayed. A
            // click left of the window reaches no list.)
            continue;
        }
        let item = item_of(step);
        let other = if item == 3 { 0 } else { 3 };
        super::list_selection::set_item_state(&ctx, program, lv, u32::MAX, 0, 3);
        super::list_selection::set_item_state(&ctx, program, lv, other, 3, 3);
        listview_proc(&ctx, program, lv, 0x1043, 0, other);
        user::set_focus(&ctx, program, lv);
        program.seen.clear();
        match action {
            '^' => keyed_click(&ctx, program, lv, MK_CONTROL, point),
            '+' => keyed_click(&ctx, program, lv, MK_SHIFT, point),
            _ => act(&ctx, program, lv, action, point),
        }
        pending = Some((format!("{step} at {point:?}"), Vec::new(), told_ours(program)));
    }
    finish(&mut pending, &name, &mut done);
    done
}

/// #1525: after a click on a check box's state image, and after a right
/// click there (version 6, LVS_EX_CHECKBOXES), the notification with code
/// -189 and the DWORD 1 follows NM_CLICK (NM_RCLICK) before the box
/// toggles; a double click's second click tells none; a click with Ctrl
/// alone on an item's image or label tells it, the DWORD 2, once the
/// button is let go before the selection changes; nothing else does (the
/// label or image clicked plain, with Shift, on no item, Space, a state
/// list without check boxes, version 5), whatever the parent answers.
/// Windows' files: 64-bit `lv1525v6-windows.txt`, version 5's
/// `lv1525-windows.txt` (none).
#[test]
fn code_189_follows_a_click_on_a_box_and_a_ctrl_click_as_on_windows() {
    let mut wrong = Vec::new();
    let mut counts = Vec::new();
    for ptr_size in [4, 8] {
        for (oracle, v6) in [(include_str!("../../testdata/lv1525v6-windows.txt"), true), (include_str!("../../testdata/lv1525-windows.txt"), false)] {
            let done = replay(oracle, v6, ptr_size);
            wrong.extend(done.wrong);
            counts.push((done.actions, done.sent));
        }
    }
    assert!(wrong.is_empty(), "{} wrong ({counts:?}):\n{}", wrong.len(), wrong.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
    assert_eq!(counts, [(852, 264), (420, 0), (852, 264), (420, 0)]);
}

/// The 32-bit program's file tells what the 64-bit one's does: the same
/// actions and notifications, the header 12 bytes (24).
#[test]
fn the_32_bit_file_tells_what_the_64_bit_one_does() {
    let words = |text: &'static str| -> Vec<String> {
        text.lines()
            .filter(|l| !l.starts_with("lv1525: double") && !l.contains("LVN_ITEMCH") && !l.starts_with("  items") && !l.starts_with("lv1066"))
            .map(|l| l.replace("header 24", "header W").replace("header 12", "header W"))
            .collect()
    };
    let wide = include_str!("../../testdata/lv1525v6-windows.txt");
    let narrow = include_str!("../../testdata/lv1525v6x86-windows.txt");
    assert_eq!(words(wide), words(narrow));
    assert!(wide.contains("code -189 header 24 kind 1") && wide.contains("code -189 header 24 kind 2"));
    assert!(narrow.contains("code -189 header 12 kind 1") && narrow.contains("code -189 header 12 kind 2"));
}

/// The notification's layout in a program of each width: the header
/// (hwndFrom the list, idFrom its id, code -189), then the DWORD, in a
/// structure of 16 bytes in a 32-bit program and 32 in a 64-bit one.
#[test]
fn the_notification_is_the_header_and_a_dword() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, lv) = program_list(ptr_size, LVS_REPORT);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = true;
        assert_eq!(listview::size_189(ptr_size == 8), if ptr_size == 8 { 32 } else { 16 });
        program.seen.clear();
        listview::notify_189(&ctx, program, lv, 2);
        let id = ctx.shared.borrow().gui.window(lv).unwrap().id;
        assert_eq!(program.seen, [Seen(-189, 2, id as i32, Some(format!("{lv:x}")))], "{ptr_size}-byte pointers");
        // Version 5 sends none.
        ctx.shared.borrow_mut().uxtheme.themed = false;
        program.seen.clear();
        listview::notify_189(&ctx, program, lv, 2);
        assert!(program.seen.is_empty());
    }
}
