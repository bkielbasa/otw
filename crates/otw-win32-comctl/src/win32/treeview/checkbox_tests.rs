//! Tests of check boxes, replayed from tree984.c on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::*;

#[test]
fn state_images_index_the_list_directly() {
    assert_eq!(state_image(0), None);
    assert_eq!(state_image(0x1000), Some(1)); // INDEXTOSTATEIMAGEMASK(1)
    assert_eq!(state_image(0x2000 | 0x2), Some(2)); // checked, selected
    assert_eq!(state_image(0x0002), None);
}

// ── #984: check boxes, replayed from tree984.c ─────────────────────

const TREE984: &str = include_str!("../testdata/tree984-windows.txt");
const TREE984_V6: &str = include_str!("../testdata/tree984v6-windows.txt");

/// tree984.c's tree in a Unicode program of comctl32 version 6 or 5:
/// "Root" with "Child one" and "Child two" (expanded) and "Second",
/// rows 18 high as Windows' were, visible in its window at 0,0.
fn tree984(ctx: &ApiContext, style: u32, v6: bool) -> Program<'_> {
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let mut program = Program::new(ctx, 4);
    program.parented(true);
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        let tree = gui.window_mut(program.hwnd).unwrap();
        (tree.style, tree.visible, tree.width, tree.height) = (0x4000_0000 | style, true, 198, 148);
        gui.window_mut(PARENT).unwrap().visible = true;
    }
    program.send(0x111B, 18, 0);
    let root = program.insert(TVI_ROOT, TVI_LAST, "Root", 0);
    let one = program.insert(root, TVI_LAST, "Child one", 0);
    let two = program.insert(root, TVI_LAST, "Child two", 0);
    let second = program.insert(TVI_ROOT, TVI_LAST, "Second", 0);
    program.send(0x1102, 2, root);
    program.order = vec![root, one, two, second];
    program.log.clear();
    program
}

fn states984(program: &mut Program) -> String {
    let order = program.order.clone();
    order.iter().map(|&h| format!(" {:x}", program.send(0x1127, h, 0xFFFF))).collect()
}

/// TVM_SETITEMW of an item's state (`mask`): its answer.
fn set_state984(program: &mut Program, item: u32, state: u32, mask: u32) -> u32 {
    let block = 0x1_4000;
    let view = View::new(program, &TVITEM, block);
    for (field, value) in [(0, TVIF_STATE), (1, item), (2, state), (3, mask)] {
        view.set(program, field, value);
    }
    program.send(0x113F, 0, block)
}

/// The oracle's section that starts with `head`, to the next one.
fn section984<'a>(oracle: &'a str, head: &str) -> Vec<&'a str> {
    let mut lines = oracle.lines().skip_while(|l| *l != head);
    lines.next().unwrap_or_else(|| panic!("{head}"));
    lines.take_while(|l| l.starts_with("   ")).collect()
}

/// What the program was told since last asked, as tree984.c prints it.
fn told984(program: &mut Program, out: &mut Vec<String>) {
    out.extend(program.log.drain(..).map(|l| format!("     {l}")));
}

/// #984: a TVS_CHECKBOXES tree as tree984.c drove it on Windows, in
/// comctl32 version 5 and 6, with and without lines and buttons:
/// state image 1 for every item inserted, the tree's own state list
/// made at its first paint (3 images, 16 or 13 square), and from the
/// selection on every step the probe took (TVM_SELECTITEM, clicks on
/// the boxes and a label, the space bar, Enter, TVM_SETITEM, the
/// parent answering NM_CLICK or TVN_ITEMCHANGING with 1) what the
/// parent was told and the items' states, line for line. (Windows'
/// NM_SETCURSOR, which only a real pointer brings, is left out.)
#[test]
fn a_check_box_tree_toggles_and_tells_as_windows_does() {
    for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
        for (name, style) in [("TVS_CHECKBOXES", TVS_CHECKBOXES), ("TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS", TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS)] {
            let lines = section984(oracle, &format!("  a tree made with {name}:"));
            let ctx = ApiContext::default();
            let mut program = tree984(&ctx, style, v6);
            let at = |prefix: &str| lines.iter().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}")).to_string();
            // Made and filled: no list yet, every item state image 1.
            assert!(at("    filled: state list").contains("state list none"));
            assert_eq!(program.send(0x1108, 2, 0), 0, "{v6} {name}: no list before the paint");
            assert_eq!(format!("    filled: states{}", states984(&mut program)), at("    filled: states"), "{v6} {name}");
            paint_of(&mut program);
            let list = program.send(0x1108, 2, 0);
            let made = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map(|l| (l.images.len(), l.width, l.height));
            let (count, side) = (made.unwrap().0, made.unwrap().1);
            assert_eq!(at("    painted: state list"), format!("    painted: state list made, {count} images {side} x {}; item height 18, indent 19", made.unwrap().2), "{v6} {name}");

            // Windows' SetFocus selected the first item unasked.
            let first = program.order[0];
            let hwnd = program.hwnd;
            select(&ctx, &mut program, hwnd, first, 0);
            program.log.clear();
            let start = lines.iter().position(|l| l.starts_with("   TVM_SELECTITEM TVGN_CARET")).unwrap();
            let expected: Vec<&str> = lines[start..].iter().copied().filter(|l| !l.contains("WM_NOTIFY -17") && !l.starts_with("    pixels") && !l.starts_with("      ")).collect();
            let mut ours = Vec::new();
            for head in expected.iter().filter(|l| l.starts_with("   ") && !l.starts_with("    ")) {
                ours.push(head.to_string());
                let number = |after: &str| head.split_once(after).map(|(_, r)| r.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse::<u32>().unwrap());
                let item = number("item ").map(|i| program.order[i as usize]);
                program.refuse = [(-2, "NM_CLICK answered 1"), (-417, "TVN_ITEMCHANGING answered 1")].iter().filter(|(_, t)| head.contains(t)).map(|c| c.0).collect();
                if head.starts_with("   TVM_SELECTITEM") {
                    program.send(0x110B, 9, item.unwrap());
                    told984(&mut program, &mut ours);
                } else if head.contains(" at ") {
                    let (x, y) = head.rsplit_once(" at ").unwrap().1.split([':', ' ']).next().unwrap().split_once(',').unwrap();
                    let point = x.parse::<u32>().unwrap() | y.parse::<u32>().unwrap() << 16;
                    program.send(user::WM_LBUTTONDOWN, 1, point);
                    program.send(0x0202, 0, point);
                    told984(&mut program, &mut ours);
                    if !head.contains("SendInput") {
                        ours.push("    (down sent)".into());
                    }
                } else if head.contains("space bar") || head.contains("Enter") {
                    if head.contains("item 2 selected") {
                        program.send(0x110B, 9, program.order[2]);
                        program.log.clear();
                    }
                    let vk = if head.contains("Enter") { 0x0D } else { 0x20 };
                    program.send(user::WM_KEYDOWN, vk, 1);
                    told984(&mut program, &mut ours);
                    ours.push("    (WM_KEYDOWN)".into());
                    ours.push(format!("    between: states{}", states984(&mut program)));
                    if vk == 0x20 {
                        program.send(0x0102, 0x20, 1);
                        told984(&mut program, &mut ours);
                        ours.push("    (WM_CHAR)".into());
                        ours.push(format!("    between: states{}", states984(&mut program)));
                    }
                    program.send(0x0101, vk, 0xC000_0001);
                    told984(&mut program, &mut ours);
                    ours.push("    (WM_KEYUP)".into());
                } else if head.starts_with("   TVM_SETITEM") {
                    let (state, mask) = match number("state image ") {
                        Some(image) => (image << 12, 0xF000),
                        None => (0x10, 0x10), // TVIS_BOLD
                    };
                    let answer = set_state984(&mut program, item.unwrap(), state, mask);
                    told984(&mut program, &mut ours);
                    ours.push(format!("    answered {answer}"));
                } else {
                    panic!("{head}");
                }
                ours.push(format!("    after: states{}", states984(&mut program)));
            }
            let expected: Vec<String> = expected.iter().map(|l| l.to_string()).collect();
            for (i, (o, e)) in ours.iter().zip(&expected).enumerate() {
                assert_eq!(o, e, "v6 {v6}, {name}, line {i}: ours {:#?}", &ours[i.saturating_sub(6)..(i + 2).min(ours.len())]);
            }
            assert_eq!(ours.len(), expected.len(), "v6 {v6}, {name}");
        }
    }
}

/// The pixels of a painted tree, a rectangle of them in tree984's
/// form (rows of COLORREFs in hex).
fn pixels984(s: &crate::win32::gfx::Surface, (x0, y0, w, h): (i32, i32, i32, i32)) -> Vec<String> {
    (y0..y0 + h).map(|y| (x0..x0 + w).map(|x| format!(" {:06x}", crate::win32::gfx::rgb_to_colorref(at(s, x, y)))).collect::<String>()).collect()
}

/// #984: the check boxes are Windows' own pixel for pixel (the
/// first 16 columns of row 0, the state image's room, before and
/// after the click that checks it), and drawn at the bottom of a
/// row in version 5, in its middle in version 6, whatever its height
/// (the "where the box is drawn" lines: the box's ink in rows 16 to
/// 40 high, TVS_NONEVENHEIGHT or not).
#[test]
fn check_boxes_are_drawn_as_windows_draws_them() {
    for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
        let lines = section984(oracle, "  a tree made with TVS_CHECKBOXES:");
        let rows = |head: &str| -> Vec<String> {
            let at = lines.iter().position(|l| l.starts_with(head)).unwrap();
            lines[at + 1..at + 19].iter().map(|l| l.trim_start().split(' ').take(16).map(|p| format!(" {p}")).collect()).collect()
        };
        let ctx = ApiContext::default();
        let mut program = tree984(&ctx, TVS_CHECKBOXES, v6);
        let s = paint_of(&mut program);
        assert_eq!(pixels984(&s, (0, 0, 16, 18)), rows("    pixels of row 0 unchecked"), "v6 {v6}");
        let root = program.order[0];
        let hwnd = program.hwnd;
        toggle(&ctx, &mut program, hwnd, root);
        let s = paint_of(&mut program);
        assert_eq!(pixels984(&s, (0, 0, 16, 18)), rows("    pixels of row 0 after"), "v6 {v6}");

        let mut checked = 0;
        for line in section984(oracle, "  where the box is drawn by the row's height:") {
            // "TVS_NONEVENHEIGHT, TVM_SETITEMHEIGHT 17 (item height 17): row 0 is 0..17 high, its label from 16; the box's ink x 2..14, y 3..15"
            let style = TVS_CHECKBOXES | if line.contains("TVS_NONEVENHEIGHT") { TVS_NONEVENHEIGHT } else { 0 };
            let number = |after: &str| line.split_once(after).unwrap().1.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse::<i32>().unwrap();
            let (asked, height) = (number("TVM_SETITEMHEIGHT "), number("(item height "));
            let ctx = ApiContext::default();
            let mut program = tree984(&ctx, style, v6);
            if asked != 0 {
                program.send(0x111B, asked as u32, 0);
            }
            assert_eq!(program.send(0x111C, 0, 0) as i32, height, "{line}");
            let s = paint_of(&mut program);
            let back = at(&s, 15, 0);
            let ink: Vec<(i32, i32)> = (0..height).flat_map(|y| (0..16).map(move |x| (x, y))).filter(|&(x, y)| at(&s, x, y) != back).collect();
            let (xs, ys) = (ink.iter().map(|p| p.0), ink.iter().map(|p| p.1));
            let found = format!("x {}..{}, y {}..{}", xs.clone().min().unwrap(), xs.max().unwrap(), ys.clone().min().unwrap(), ys.max().unwrap());
            assert_eq!(found, line.rsplit_once("the box's ink ").unwrap().1, "v6 {v6}: {line}");
            checked += 1;
        }
        assert_eq!(checked, 16);
    }
}

/// #984: TVM_HITTEST along tree984's rows: the check box from the
/// row's own start (version 6: 3 further right, the button column
/// too), the label after it.
#[test]
fn a_check_box_is_hit_where_windows_hits_it() {
    for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
        for (name, style) in [("TVS_CHECKBOXES", TVS_CHECKBOXES), ("TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS", TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS)] {
            let ctx = ApiContext::default();
            let mut program = tree984(&ctx, style, v6);
            paint_of(&mut program);
            for line in section984(oracle, &format!("  a tree made with {name}:")).iter().filter(|l| l.starts_with("    TVM_HITTEST along row")) {
                // "TVM_HITTEST along row 1 (label 35..90, 18..36) at y 27: 0:8 19:40 35:4 91:20"
                let row: usize = line["    TVM_HITTEST along row ".len()..].split(' ').next().unwrap().parse().unwrap();
                let y: u32 = line.split_once(" at y ").unwrap().1.split(':').next().unwrap().parse().unwrap();
                let windows: Vec<&str> = line.rsplit_once(": ").unwrap().1.split(' ').collect();
                let to_label = windows.iter().position(|w| w.ends_with(":4")).unwrap();
                let mut found = Vec::new();
                let mut last = u32::MAX;
                for x in 0..120 {
                    let _ = program.write_u32(0x3_0000, x);
                    let _ = program.write_u32(0x3_0004, y);
                    assert_eq!(program.send(0x1111, 0, 0x3_0000), program.order[row]);
                    let flags = program.read_u32(0x3_0008).unwrap();
                    if flags != last {
                        found.push(format!("{x}:{flags:x}"));
                        last = flags;
                    }
                }
                assert_eq!(found[..=to_label], windows[..=to_label], "v6 {v6}: {line}");
            }
        }
    }
}

/// #984: TVS_CHECKBOXES added with SetWindowLong after the items
/// gives each without a state image state image 1 (version 6
/// telling TVN_ITEMCHANGING and TVN_ITEMCHANGED for each; Windows'
/// hidden root item's, "item 9", has no twin here) and the tree its
/// list at once; taken off, the states stay. A list the program set
/// stays the tree's; taken away, the next paint makes another. The
/// parent's NM_TVSTATEIMAGECHANGING answered 1 keeps a version 6 box
/// as it was, and TVN_ITEMCHANGING answered 1 an item's state.
#[test]
fn the_style_and_the_parents_answers_shape_the_check_boxes_as_on_windows() {
    for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
        let lines = section984(oracle, "  the style added after the items:");
        let ctx = ApiContext::default();
        let mut program = tree984(&ctx, TVS_HASLINES, v6);
        let hwnd = program.hwnd;
        assert_eq!(format!("    filled without it: states{}", states984(&mut program)), lines[0]);
        let restyle = |program: &mut Program, on: bool| {
            let old = program.ctx.shared.borrow().gui.window(hwnd).unwrap().style;
            let new = if on { old | TVS_CHECKBOXES } else { old & !TVS_CHECKBOXES };
            program.ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = new;
            let _ = program.write_u32(0x5_0000, old);
            let _ = program.write_u32(0x5_0004, new);
            program.send(user::WM_STYLECHANGED, (-16i32) as u32, 0x5_0000);
        };
        let mut ours = vec![lines[0].to_string(), lines[1].to_string()];
        restyle(&mut program, true);
        told984(&mut program, &mut ours);
        ours.push(format!("    the style added: states{}", states984(&mut program)));
        ours.push("   TVM_SETITEM item 1 state image 0:".into());
        let one = program.order[1];
        let answer = set_state984(&mut program, one, 0, 0xF000);
        told984(&mut program, &mut ours);
        ours.push(format!("    answered {answer}"));
        ours.push(format!("    after: states{}", states984(&mut program)));
        restyle(&mut program, false);
        told984(&mut program, &mut ours);
        ours.push(format!("    taken off: states{}", states984(&mut program)));
        restyle(&mut program, true);
        told984(&mut program, &mut ours);
        ours.push(format!("    added again: states{}", states984(&mut program)));
        let expected: Vec<String> = lines.iter().filter(|l| !l.contains("item 9") && !l.contains("state list")).map(|l| l.to_string()).collect();
        let ours: Vec<String> = ours.into_iter().filter(|l| !l.contains("state list")).collect();
        assert_eq!(ours, expected, "v6 {v6}");
        let list = program.send(0x1108, 2, 0);
        assert_eq!(ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>()[&list].images.len(), 3, "v6 {v6}: made with the style");

        // The program's list stays; with none the next paint makes one.
        let ctx = ApiContext::default();
        let mut program = tree984(&ctx, TVS_CHECKBOXES, v6);
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(0x00A1_0007, crate::win32::commctrl::ImageList { width: 13, height: 13, ..Default::default() });
        assert_eq!(program.send(0x1109, 2, 0x00A1_0007), 0, "TVM_SETIMAGELIST answered 0");
        paint_of(&mut program);
        assert_eq!(program.send(0x1108, 2, 0), 0x00A1_0007, "v6 {v6}: the program's");
        assert_eq!(program.send(0x1109, 2, 0), 0x00A1_0007);
        paint_of(&mut program);
        let own = program.send(0x1108, 2, 0);
        assert_ne!(own, 0, "v6 {v6}: made again");
        assert_eq!(program.send(0x1109, 2, 0), own, "its own given back");
        paint_of(&mut program);
        assert!(program.send(0x1108, 2, 0) != 0);

        // NM_TVSTATEIMAGECHANGING answered 1: version 6 keeps the box
        // (version 5 does not ask). TVN_ITEMCHANGING answered 1: version
        // 6 keeps the state, version 5 does not ask.
        let ctx = ApiContext::default();
        let mut program = tree984(&ctx, TVS_CHECKBOXES, v6);
        let (root, one) = (program.order[0], program.order[1]);
        program.refuse = vec![-24];
        program.send(user::WM_LBUTTONDOWN, 1, 8 | 9 << 16);
        assert_eq!(program.send(0x1127, root, 0xF000), if v6 { 0x1000 } else { 0x2000 }, "v6 {v6}");
        program.refuse = vec![-417];
        assert_eq!(set_state984(&mut program, one, 0x2010, 0xF010), 1);
        assert_eq!(program.send(0x1127, one, 0xFFFF), if v6 { 0x1000 } else { 0x2010 }, "v6 {v6}");
    }
}

/// #984: without TVS_CHECKBOXES an item has no state image, the space
/// bar toggles nothing, and version 6 still tells TVN_ITEMCHANGING
/// and TVN_ITEMCHANGED round the selection and TVM_SETITEM.
#[test]
fn a_tree_without_check_boxes_tells_item_changes_in_version_6() {
    for (oracle, v6) in [(TREE984, false), (TREE984_V6, true)] {
        let lines = section984(oracle, "  a tree without TVS_CHECKBOXES:");
        let ctx = ApiContext::default();
        let mut program = tree984(&ctx, TVS_HASLINES, v6);
        let mut ours = vec![format!("    filled: states{}", states984(&mut program)), "   TVM_SELECTITEM item 2:".into()];
        program.send(0x110B, 9, program.order[2]);
        told984(&mut program, &mut ours);
        ours.push("   TVM_SETITEM item 1 state image 2:".into());
        let one = program.order[1];
        let answer = set_state984(&mut program, one, 0x2000, 0xF000);
        told984(&mut program, &mut ours);
        ours.push(format!("    answered {answer}"));
        ours.push(format!("    after: states{}", states984(&mut program)));
        let expected: Vec<String> = lines.iter().take(ours.len()).map(|l| l.to_string()).collect();
        assert_eq!(ours, expected, "v6 {v6}");
        program.send(user::WM_KEYDOWN, 0x20, 1);
        assert_eq!(format!("    after: states{}", states984(&mut program)), *lines.last().unwrap(), "v6 {v6}: the space bar");
    }
}

/// #984: a check box toggles 1 to 2, 2 to 1, 3 to 2.
#[test]
fn a_check_box_toggles_between_its_two_images() {
    assert_eq!([1, 2, 3].map(toggled), [2, 1, 2]);
}
