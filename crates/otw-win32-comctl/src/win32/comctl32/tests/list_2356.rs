//! #2356 and #2357: LVM_SETCALLBACKMASK, and what a list that asks its
//! parent for its items (LVS_OWNERDATA) asks and tells it outside a
//! paint, against Windows' lines (`scripts/windows-oracle/lv2356.c`, run
//! 51921981555; `testdata/lv2356-windows.txt` and
//! `lv2356v6-windows.txt`).
//!
//! The kept lines are replayed as they are: each line of a list's part
//! that names a message, a paint, a key or the focus is done to OTW's
//! list, and what OTW's list then tells and asks its parent, and
//! answers, is compared with the lines under it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{image_list_of, sized_list};
use super::*;

const V5: &str = include_str!("../../testdata/lv2356-windows.txt");
const V6: &str = include_str!("../../testdata/lv2356v6-windows.txt");

const LVS_SHOWSELALWAYS: u32 = 0x8;
const LVS_OWNERDATA: u32 = 0x1000;

/// The lines of `oracle`'s section `name` ("mask:", ...).
fn section<'a>(oracle: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let name = name.to_string();
    oracle.lines().skip_while(move |l| *l != name).skip(1).take_while(|l| l.starts_with(' '))
}

/// A kept line that names something done, what the list then told and
/// asked its parent (the lines "notify NAME ..." without the name; a
/// message the probe sent prints after them, another line before), the
/// answer ("-> ...") and what the probe's parent answered
/// LVN_ODFINDITEM ("(find ... -> N)").
struct Op<'a> {
    line: &'a str,
    notes: Vec<String>,
    answer: Option<&'a str>,
    found: Option<i32>,
    /// OTW goes on after Windows' lines (see where it is set).
    more_after: bool,
}

/// The part of list `name` in `oracle`'s section.
fn ops<'a>(oracle: &'a str, section_name: &str, name: &str) -> Vec<Op<'a>> {
    let made = format!("  create {name} ");
    let prefix = format!("    notify {name} ");
    let mut ops: Vec<Op<'a>> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let mut open = false;
    for line in section(oracle, section_name).skip_while(|l| !l.starts_with(&made)).skip(1).take_while(|l| !l.starts_with("  create ")) {
        if let Some(note) = line.strip_prefix(&prefix) {
            // (LVN_KEYDOWN is not what these tests are about.)
            if !note.starts_with("LVN_KEYDOWN") {
                pending.push(note.trim_end_matches(" changed 8 pt 0 0 lparam 0").to_string());
            }
        } else if let Some(answer) = line.strip_prefix("    -> ") {
            let op = ops.last_mut().unwrap();
            op.notes = core::mem::take(&mut pending);
            op.answer = Some(answer);
            open = false;
        } else if line.starts_with("    focus is") {
            ops.last_mut().unwrap().notes = core::mem::take(&mut pending);
            open = false;
        } else if let Some(found) = line.trim().strip_prefix("(find ") {
            ops.last_mut().unwrap().found = Some(found.rsplit(' ').next().unwrap().trim_end_matches(')').parse().unwrap());
        } else {
            assert!(!line.starts_with("    "), "{line}");
            if open {
                ops.last_mut().unwrap().notes = core::mem::take(&mut pending);
            }
            let sent = line.contains(" -> ") && line.contains(" le=");
            ops.push(Op { line, notes: if sent { core::mem::take(&mut pending) } else { Vec::new() }, answer: None, found: None, more_after: false });
            open = !sent;
        }
    }
    if open {
        ops.last_mut().unwrap().notes = pending;
    }
    assert!(!ops.is_empty(), "{section_name} {name}");
    ops
}

/// What the parent was told and asked since the last time, as the
/// probe prints it.
fn told(program: &mut Program) -> Vec<String> {
    let states = core::mem::take(&mut program.asked_states);
    let mut asked = core::mem::take(&mut program.asked).into_iter().zip(states);
    core::mem::take(&mut program.seen)
        .into_iter()
        .filter_map(|Seen(code, a, b, more)| match code {
            -150 | -177 => {
                let ((item, sub, mask, max), state) = asked.next().unwrap();
                let state = if mask & 8 != 0 { format!(" statemask {state:x}") } else { String::new() };
                Some(format!("LVN_GETDISPINFOA item {item} sub {sub} mask {mask:x} max {max}{state}"))
            }
            -100 | -101 => {
                let more = more.unwrap();
                let (new, old) = more.split_once(' ').unwrap();
                Some(format!("{} item {a} sub {b} new {new} old {old}", if code == -100 { "LVN_ITEMCHANGING" } else { "LVN_ITEMCHANGED" }))
            }
            -113 => Some(format!("LVN_ODCACHEHINT from {a} to {b}")),
            -152 | -179 => Some(format!("LVN_ODFINDITEMA start {a} flags {b:x}")),
            -7 => Some("NM_SETFOCUS".into()),
            -8 => Some("NM_KILLFOCUS".into()),
            _ => None,
        })
        .collect()
}

fn paint(ctx: &ApiContext, program: &mut Program, list: u32) {
    let gdi = |program: &mut Program, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, program, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value;
    let dc = gdi(program, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(program, "CreateBitmap", &[320, 200, 1, 32, 0]);
    gdi(program, "SelectObject", &[dc, bitmap]);
    send(ctx, program, list, 0x000F, dc, 0);
}

fn focus(ctx: &ApiContext, program: &mut Program, hwnd: u32) {
    ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
    send(ctx, program, hwnd, 0x0007, 0, 0);
}

/// LVM_FINDITEMA's LVFINDINFO as the probe's `find` gives it: the flags
/// and the text of what it calls the search.
fn find_info(what: &str) -> (u32, Option<&'static str>) {
    match what {
        "string cb7" => (2, Some("cb7")),
        "string none" => (2, Some("none")),
        "string past the end" => (2, Some("x")),
        "partial cb" => (8, Some("cb")),
        "string wrap" => (0x22, Some("cb1")),
        "param" => (1, None),
        "nearest" => (0x40, None),
        _ => panic!("{what}"),
    }
}

/// Do each of `ops` to `list` and compare what it answers, tells and
/// asks with Windows'; a line that is none of the things done is a
/// heading of the probe's, `heading`'s to act on.
fn replay(ctx: &ApiContext, program: &mut Program, list: u32, what: &str, ops: &[Op], mut heading: impl FnMut(&str, &ApiContext, &mut Program)) {
    told(program);
    let hex = |word: &str| u32::from_str_radix(word, 16).unwrap();
    let number = |word: &str| word.parse::<i64>().unwrap() as u32;
    for op in ops {
        let words: Vec<&str> = op.line.split_whitespace().collect();
        let answer = match words[..] {
            [_, message, wparam, lparam, "->", result, _] if message.starts_with("LVM_") => {
                let message = match message {
                    "LVM_GETCALLBACKMASK" => 0x100A,
                    "LVM_SETCALLBACKMASK" => 0x100B,
                    "LVM_ENSUREVISIBLE" => 0x1013,
                    "LVM_UPDATE" => 0x102A,
                    other => panic!("{other}"),
                };
                assert_eq!(listview_proc(ctx, program, list, message, number(wparam), number(lparam)), number(result), "{what}: {}", op.line);
                None
            }
            ["LVM_GETITEMSTATE", item, mask] => Some(format!("{:x}", listview_proc(ctx, program, list, 0x102C, number(item), hex(mask)))),
            ["LVM_GETITEMA", item, "mask", mask, "stateMask", state_mask] => {
                let at = 0x5_1000;
                let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, at);
                for (field, value) in [(0, hex(mask)), (1, number(item)), (2, 0), (3, 0), (4, hex(state_mask)), (5, 0x5_3000), (6, 64)] {
                    view.set(program, field, value);
                }
                let ok = listview_proc(ctx, program, list, 0x1005, 0, at);
                Some(format!("{ok} state {:x}", view.get32(program, 3)))
            }
            ["LVM_SETITEMSTATE", item, "state", state, "mask", mask] => {
                let at = 0x5_1000;
                let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, at);
                for (field, value) in [(0, 8), (3, hex(state)), (4, hex(mask))] {
                    view.set(program, field, value);
                }
                Some(listview_proc(ctx, program, list, 0x102B, number(item), at).to_string())
            }
            ["LVM_GETNEXTITEM", "-1", which] => Some((listview_proc(ctx, program, list, 0x100C, u32::MAX, if which == "LVNI_SELECTED" { 2 } else { 1 }) as i32).to_string()),
            ["LVM_GETSELECTEDCOUNT"] => Some(listview_proc(ctx, program, list, 0x1032, 0, 0).to_string()),
            ["LVM_FINDITEMA", .., "from", start] => {
                let search = op.line.trim().strip_prefix("LVM_FINDITEMA ").unwrap().rsplit_once(" from ").unwrap().0;
                let (flags, text) = find_info(search);
                let (at, ptr) = (0x5_4000, program.ptr_size());
                program.write_bytes(at, &[0; 48]).unwrap();
                program.write_u32(at, flags).unwrap();
                if let Some(text) = text {
                    program.write_bytes(at + 0x100, &[text.as_bytes(), b"\0"].concat()).unwrap();
                    program.write_u32(at + ptr, at + 0x100).unwrap();
                }
                program.write_u32(at + 2 * ptr, 77).unwrap();
                program.found = op.found.unwrap_or(-1) as u32;
                let got = listview_proc(ctx, program, list, 0x100D, number(start), at) as i32;
                // (The parent is given the program's text.)
                if let Some((_, _, given)) = program.finds.pop() {
                    assert_eq!(given.as_deref(), text, "{what}: {}", op.line);
                }
                Some(got.to_string())
            }
            ["paint", ..] => {
                paint(ctx, program, list);
                None
            }
            ["focus", _] => {
                focus(ctx, program, list);
                None
            }
            [_, "key", key] => {
                send(ctx, program, list, 0x0100, number(key), 1);
                None
            }
            _ => {
                heading(op.line.trim(), ctx, program);
                None
            }
        };
        assert_eq!(answer.as_deref(), op.answer, "{what}: {}", op.line);
        let mut got = told(program);
        if op.more_after {
            got.truncate(op.notes.len());
        }
        assert_eq!(got, op.notes, "{what}: {}", op.line);
    }
}

/// A report as the probe's `kept_report`: 320 x 200 with a client edge,
/// LVS_SHOWSELALWAYS, columns of 120 and 80, four items, and a text of
/// item 1's subitem (the others' the parent keeps).
fn kept_report(ptr_size: u32, v6: bool, ex_style: u32) -> (ApiContext, Program, u32) {
    let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let list = sized_list(&ctx, &mut program, LVS_REPORT | LVS_SHOWSELALWAYS, 320, 200);
    if ex_style != 0 {
        listview_proc(&ctx, &mut program, list, 0x1036, ex_style, ex_style);
    }
    fill(&ctx, &mut program, list, &[("Name", 120), ("More", 80)], &["Alpha", "Beta", "Gamma", "Delta"]);
    set_text(&ctx, &mut program, list, 1, 1, "more");
    program.dispinfo = ("cb".into(), 0, 0);
    (ctx, program, list)
}

/// LVM_SETITEMTEXTW.
pub(super) fn set_text(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, sub: u32, text: &str) {
    let (at, buffer) = (0x5_1000, 0x5_2000);
    program.write_bytes(buffer, &crate::win32::nt6::testing::wide(text)).unwrap();
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, at);
    for (field, value) in [(0, 1), (2, sub), (5, buffer)] {
        view.set(program, field, value);
    }
    assert_eq!(listview_proc(ctx, program, list, 0x1074, index, at), 1);
}

/// LVM_INSERTITEMW of a text (None: LPSTR_TEXTCALLBACK) and an image.
fn insert(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, text: Option<&str>, image: i32) {
    let (at, buffer) = (0x5_1000, 0x5_2000);
    if let Some(text) = text {
        program.write_bytes(buffer, &crate::win32::nt6::testing::wide(text)).unwrap();
    }
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, at);
    for (field, value) in [(0, 3), (1, index), (2, 0), (5, if text.is_some() { buffer } else { u32::MAX }), (7, image as u32)] {
        view.set(program, field, value);
    }
    assert_eq!(listview_proc(ctx, program, list, 0x104D, 0, at), index);
}

/// A list whose parent keeps its `items`, as the probe's "virtual".
fn virtual_report(ptr_size: u32, v6: bool, items: u32) -> (ApiContext, Program, u32) {
    let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let list = sized_list(&ctx, &mut program, LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS, 320, 200);
    fill(&ctx, &mut program, list, &[("Name", 120), ("More", 80)], &[]);
    // (Small images of 16, as the probe's: its rows are as high.)
    listview_proc(&ctx, &mut program, list, 0x1003, 1, image_list_of(&ctx, 0x00A1_0010, 16));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x102F, items, 0), 1);
    program.dispinfo = ("cb".into(), 0, 0);
    (ctx, program, list)
}

/// #2356: the stateMask an item's state is asked with, for each mask
/// the probe set and each LVM_GETITEMSTATE it sent.
#[test]
fn the_state_is_asked_for_the_callback_masks_bits_of_what_is_wanted() {
    // A list that keeps its items, and version 5's that does not.
    assert_eq!(asked_state(0, false, 0xFFFF), None);
    assert_eq!(asked_state(0xFF00, false, 0xFFFF), Some(0xFF00));
    assert_eq!(asked_state(0xFF00, false, 0xF00), Some(0xF00));
    assert_eq!(asked_state(0xFF00, false, 0xF000), Some(0xF000));
    assert_eq!(asked_state(0xFF00, false, 3), None);
    assert_eq!(asked_state(3, false, 2), Some(2));
    assert_eq!(asked_state(3, false, 0xF00), None);
    assert_eq!(asked_state(0xFFFF_FFFF, false, 0xFFFF_FFFF), Some(0xFFFF_FFFF));
    // Version 6's list of LVS_OWNERDATA: the overlay image's bits of its
    // own accord, and with a mask only the mask's.
    assert_eq!(asked_state(0, true, 0xFFFF), Some(0xF00));
    assert_eq!(asked_state(0, true, 0xF04), Some(0xF00));
    assert_eq!(asked_state(0, true, 0xF003), None);
    assert_eq!(asked_state(3, true, 0xFFFF), Some(3));
    assert_eq!(asked_state(3, true, 0xF00), Some(0));
    assert_eq!(asked_state(3, true, 0xF000), None);
    assert_eq!(asked_state(0xFF00, true, 0xF000), Some(0xF000));
    // The parent's bits of its answer, no others.
    assert_eq!(merged(0x1102, 0x2205, 0xFF00), 0x2202);
}

/// #2356: a list that keeps its items keeps every bit it is given under
/// a callback mask too (LVM_SETITEMSTATE tells of the kept ones, and
/// they are there when the mask is taken away), and asks its parent for
/// the mask's bits when the program reads them (LVM_GETITEMSTATE,
/// LVM_GETITEM) and when it draws; LVM_GETNEXTITEM and
/// LVM_GETSELECTEDCOUNT go by the kept ones. Both versions (version 6
/// printed the same lines), 32- and 64-bit.
#[test]
fn a_kept_lists_callback_mask_is_asked_as_windows_asks_it() {
    for v6 in [false, true] {
        for ptr_size in [4, 8] {
            let what = format!("{ptr_size} {v6}");
            // The parent's states: item 1 focused and cut, state image 2,
            // overlay 2; item 2 state image 3.
            let (ctx, mut program, list) = kept_report(ptr_size, v6, 0);
            program.item_states[1] = 0x2205;
            program.item_states[2] = 0x3000;
            replay(&ctx, &mut program, list, &what, &ops(V5, "mask:", "kept"), |_, _, _| {});
            // Items 2 and 3 selected, 2 focused.
            let (ctx, mut program, list) = kept_report(ptr_size, v6, 0);
            program.item_states[2] = 3;
            program.item_states[3] = 2;
            replay(&ctx, &mut program, list, &what, &ops(V5, "mask:", "kept-sel"), |_, _, _| {});
        }
    }
}

/// #2356: a check box is toggled from the state image the parent says
/// the item has (Space on an item the list keeps unchecked and the
/// parent too: "mask 8 max -1 statemask f000", then "new 2000 old
/// 1000"), and what the list keeps is what is changed.
#[test]
fn a_check_box_under_a_callback_mask_is_toggled_from_the_parents_state() {
    for v6 in [false, true] {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = kept_report(ptr_size, v6, 4);
            program.item_states[1] = 0x2000;
            program.item_states[2] = 0x1000;
            // (After Space's lines OTW asks the item to be selected
            // again, "new 2 old 2", as #1237 measured of a list without
            // a callback mask; this probe's list was not asked that.
            // Which of the two differences made it so is not known.)
            let mut ops = ops(V5, "mask:", "kept-checks");
            ops.iter_mut().find(|op| op.line.ends_with(" key 32")).unwrap().more_after = true;
            replay(&ctx, &mut program, list, &format!("{ptr_size} {v6}"), &ops, |_, _, _| {});
        }
    }
}

/// #2356: what a paint asks under a callback mask in a report (in
/// Windows' order: version 6 asks LVIS_DROPHILITED before an item's
/// stage) and in the other views (each item's asks; OTW's icon views
/// ask before they draw, so not in Windows' order).
#[test]
fn a_paint_asks_the_state_with_what_the_parent_keeps_of_an_item() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for ptr_size in [4, 8] {
            for (name, view) in [("report-ff00", LVS_REPORT), ("report-f", LVS_REPORT), ("icon-ff00", LVS_ICON), ("list-ffff", LVS_LIST)] {
                if v6 && name == "icon-ff00" {
                    continue;
                }
                let what = format!("{ptr_size} {v6} {name}");
                let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
                ctx.shared.borrow_mut().uxtheme.themed = v6;
                let list = sized_list(&ctx, &mut program, view | LVS_SHOWSELALWAYS, 320, 200);
                fill(&ctx, &mut program, list, &[("Name", 120), ("More", 80)], &[]);
                insert(&ctx, &mut program, list, 0, Some("Alpha"), 0);
                insert(&ctx, &mut program, list, 1, None, -1);
                insert(&ctx, &mut program, list, 2, Some("Gamma"), -1);
                program.dispinfo = ("cb".into(), 0, 0);
                program.item_states[1] = 0x1102;
                let mut ops = ops(oracle, "views:", name);
                if view == LVS_REPORT {
                    replay(&ctx, &mut program, list, &what, &ops, |_, _, _| {});
                    continue;
                }
                let paint_op = ops.pop().unwrap();
                replay(&ctx, &mut program, list, &what, &ops, |_, _, _| {});
                assert!(paint_op.line.starts_with("  paint "), "{what}");
                paint(&ctx, &mut program, list);
                let (mut got, mut wanted) = (told(&mut program), paint_op.notes);
                got.sort();
                wanted.sort();
                assert_eq!(got, wanted, "{what}");
            }
        }
    }
}

/// #2356: a list that asks its parent for its items keeps the selection
/// and the focus, and asks for the callback mask's bits: version 5 none
/// without a mask, version 6 the overlay image's ("statemask f00"), and
/// with a mask that has none of them "statemask 0".
#[test]
fn a_virtual_lists_callback_mask_is_asked_as_windows_asks_it() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = virtual_report(ptr_size, v6, 4);
            replay(&ctx, &mut program, list, &format!("{ptr_size} {v6}"), &ops(oracle, "virtual:", "virtual"), |line, _, program| {
                assert!(line.starts_with("callback mask "), "{line}");
                program.item_states[1] = 0x2205;
                program.item_states[2] = 0x1102;
            });
        }
    }
}

/// #2357: outside a paint, a report that asks its parent for its items
/// asks an item's indent after it tells of its state, sends
/// LVN_ODCACHEHINT before it tells of a deselection of all (twice for a
/// key) and as it loses the focus (version 5 as it takes it too), lets
/// its parent find an item (LVN_ODFINDITEM, whose answer is
/// LVM_FINDITEM's), and version 6 asks the indent of an item made
/// visible.
#[test]
fn a_virtual_list_asks_and_tells_its_parent_outside_a_paint_as_windows_does() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = virtual_report(ptr_size, v6, 100);
            replay(&ctx, &mut program, list, &format!("{ptr_size} {v6}"), &ops(oracle, "outside:", "virtual"), |line, ctx, program| {
                if line == "the focus leaves" {
                    // (The probe's last click was on item 3.)
                    let at = 0x5_1000;
                    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, at);
                    for (field, value) in [(0, 8), (3, 3), (4, 3)] {
                        view.set(program, field, value);
                    }
                    listview_proc(ctx, program, list, 0x102B, 3, at);
                    told(program);
                    ctx.shared.borrow_mut().gui.focus_hwnd = PARENT;
                    send(ctx, program, list, 0x0008, 0, 0);
                }
            });
        }
    }
}
