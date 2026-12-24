//! Tests of the BUTTON control.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::tests::*;

/// #887, as Windows (LABELS6 guest, run 50394543470, "nnnnn mm
/// nnnnnn" in DejaVu Sans 16 and 24: 150 and 229 wide, lines of 19
/// and 28): BCM_GETIDEALSIZE of comctl32 version 6's button. A push
/// button 158 x 27 and 237 x 36; a check box and a radio button 170
/// x 21 and 251 x 30; a BS_PUSHLIKE check box 176 x 27 and 257 x 36;
/// a three-state box, a group box and a button without a label the
/// size they have. Version 5's button answers 0 and leaves the SIZE
/// alone.
/// Segoe UI's widths of "n", "m" and the blank at 16 and 12 pixels
/// (`taskdlg.c` round 959, run 50496667160: "nnnnn mm nnnnnn" 135 and
/// 105, each the sum of its letters').
fn segoe_width(text: &[u16], n: i32, m: i32, blank: i32) -> i32 {
    text.iter().map(|u| match *u as u8 { b'n' => n, b'm' => m, b' ' => blank, other => panic!("no width for {:?}", other as char) }).sum()
}

/// "60:58x41" tokens: the width given and the answer.
fn given_answers(answers: &str) -> Vec<(i32, (i32, i32))> {
    answers
        .split_whitespace()
        .filter_map(|token| {
            let (given, size) = token.split_once(':')?;
            let (w, h) = size.split('(').next()?.split_once('x')?;
            Some((given.parse().ok()?, (w.parse().ok()?, h.parse().ok()?)))
        })
        .collect()
}

/// #959: BCM_GETIDEALSIZE of a command link, every answer Windows
/// gave for a title and a note of "n", "m" and blanks, whatever font
/// the button had (`command_link_ideal`): the texts in the theme's
/// fonts broken into what is left of the width given, 41 high at
/// least; a title wider than the room cut to the letters that fit
/// when it is one word; the shield's 16 pixels in the arrow's place.
#[test]
fn a_command_links_ideal_size_is_what_windows_measured() {
    let title_width = |t: &[u16]| segoe_width(t, 9, 14, 4);
    let note_width = |t: &[u16]| segoe_width(t, 7, 11, 3);
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let plain = |s: &str| s.chars().all(|c| matches!(c, 'n' | 'm' | ' '));
    let mut checked = 0;
    for line in include_str!("../testdata/button-ideal-windows.txt").lines() {
        let Some(rest) = line.strip_prefix("r959 b command link") else { continue };
        // ", font F, title "T", note "N": answers", or " wrapping, title "T": answers".
        let Some((head, answers)) = rest.split_once("\": ") else { continue };
        let Some((_, title)) = head.split_once("title \"") else { continue };
        let (title, note) = match title.split_once("\", note \"") {
            Some((title, note)) => (title, if note == "(none)" { "" } else { note }),
            None => (title, ""),
        };
        if !plain(title) || !plain(note) {
            continue;
        }
        for (given, size) in given_answers(answers) {
            assert_eq!(command_link_ideal(&units(title), &units(note), command_link_padding(false, true), given, &title_width, &note_width), size, "{title:?} {note:?} given {given}");
            checked += 1;
        }
    }
    assert_eq!(checked, 514, "the answers replayed");
    // The shield: "nnnnn mm nnnnnn" given 100 is 90 x 83 (94 x 83 with the arrow).
    assert_eq!(command_link_ideal(&units("nnnnn mm nnnnnn"), &[], command_link_padding(true, true), 100, &title_width, &note_width), (90, 83));
    assert_eq!(command_link_padding(false, false), 14, "no arrow (a task dialog's TDF_USE_COMMAND_LINKS_NO_ICON)");
}

/// #959: a button with an image (BM_SETIMAGE, or BCM_SETIMAGELIST's
/// list) and with the shield, as Windows measured them
/// (`taskdlg.c`, run 50481261240, the "ideal image" lines; round
/// 959, run 50496667160, the "shield" lines): the image beside the
/// label (and 6 round it in a push button), above or below it, or
/// alone; a check box's BM_SETIMAGE image only with BS_ICON or
/// BS_BITMAP; the shield 16 pixels more in a push or split button.
#[test]
fn a_buttons_ideal_size_counts_its_image_and_shield() {
    let ctx = ApiContext::default();
    if dejavu(&ctx).is_none() {
        return;
    }
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let icon = |size: i32| {
        let image = crate::win32::icon::IconImage { width: size, height: size, pixels: vec![None; (size * size) as usize] };
        let handle = 0x0050_1000 + size as u32;
        ctx.shared.borrow_mut().gui.icons.insert(handle, crate::win32::icon::Icon { large: image.clone(), small: image });
        handle
    };
    let button = |style: u32, title: &str, extras: crate::win32::ButtonExtras| {
        let hwnd = 0x900 + ctx.shared.borrow().gui.windows.len() as u32 * 4;
        let font = font_handle(&ctx, "DejaVu Sans", -16);
        let mut window = crate::win32::GuestWindow { hwnd, class: "Button".into(), style: WS_CHILD | style, title: title.into(), font, width: 50, height: 20, ..Default::default() };
        window.control.button = extras;
        ctx.shared.borrow_mut().gui.windows.push(window);
        hwnd
    };
    let mut checked = 0;
    for line in include_str!("../testdata/button-ideal-windows.txt").lines() {
        // "ideal image list: push, images 16 x 16, margins 1 2 3 4, align 2, with a label 150 wide: set 1, returned 1, 158x49; ..."
        // "ideal image: check box BS_ICON, icon 16, with a label 150 wide: returned 1, 202x32; ..."
        let (list, rest) = match (line.strip_prefix("ideal image list: "), line.strip_prefix("ideal image: ")) {
            (Some(rest), _) => (true, rest),
            (None, Some(rest)) => (false, rest),
            _ => continue,
        };
        let fields: Vec<&str> = rest.split(", ").collect();
        let label = if rest.contains("with a label") { "nnnnn mm nnnnnn" } else { "" };
        let kind = fields[0];
        let mut style = if kind.starts_with("push") { 0 } else { 3 };
        if kind.ends_with("BS_ICON") {
            style |= BS_ICON;
        } else if kind.ends_with("BS_BITMAP") {
            style |= BS_BITMAP;
        }
        let size = rest.split("returned 1, ").nth(1).and_then(|s| s.split(';').next()).and_then(|s| s.split_once('x')).map(|(w, h)| (w.parse::<i32>().unwrap(), h.parse::<i32>().unwrap())).unwrap();
        let mut extras = crate::win32::ButtonExtras::default();
        if list {
            let numbers = |field: &str, key: &str| -> Vec<i32> { field.trim_start_matches(key).split([' ', 'x']).filter_map(|n| n.parse().ok()).collect() };
            let images = numbers(fields[1], "images ");
            let margins = numbers(fields[2], "margins ");
            let align = numbers(fields[3], "align ")[0] as u32;
            extras.list = Some(crate::win32::ButtonImageList { list: 1, size: (images[0], images[1]), margins: [margins[0], margins[1], margins[2], margins[3]], align });
        } else if fields[1].contains("bitmap") || fields[1] == "no image" {
            // (A bitmap's lines: `ideal_with_image` below.)
            if fields[1] == "no image" {
                assert_eq!(button_ideal_size(&ctx, button(style, label, extras)), Some(size), "{line}");
                checked += 1;
            }
            continue;
        } else {
            // LoadIcon's icons, whatever size asked: 32 x 32.
            extras.image = (IMAGE_ICON, icon(32));
        }
        assert_eq!(button_ideal_size(&ctx, button(style, label, extras)), Some(size), "{line}");
        checked += 1;
    }
    assert_eq!(checked, 50, "the lines replayed");
    // A bitmap 24 x 18: a push button 182 x 27, a BS_BITMAP check box 194 x 21.
    assert_eq!(ideal_with_image((158, 27), (24, 18), [0; 4], 0, true), (182, 27));
    assert_eq!(ideal_with_image((170, 21), (24, 18), [0; 4], 0, false), (194, 21));
    // The shield.
    let shielded = crate::win32::ButtonExtras { shield: true, ..Default::default() };
    for (style, size) in [(0x0, (174, 27)), (0xC, (206, 27)), (0x3, (170, 21)), (0x3 | 0x1000, (46, 27))] {
        let title = if style & 0x1000 != 0 { "nn" } else { "nnnnn mm nnnnnn" };
        assert_eq!(button_ideal_size(&ctx, button(style, title, shielded.clone())), Some(size), "style {style:#x}");
    }
    assert_eq!(button_ideal_size_given(&ctx, button(BS_MULTILINE, "nnnnn mm nnnnnn", shielded.clone()), (100, 0)), Some((114, 46)), "after the label is broken");
    assert_eq!(button_ideal_size(&ctx, button(0, "", shielded)), Some((50, 20)), "no label: the button's size");
}

/// #959: BM_SETIMAGE, BCM_SETNOTE, BCM_GETNOTE and BCM_SETSHIELD
/// answer as Windows' (`taskdlg.c` round 959, run 50496667160).
#[test]
fn a_buttons_image_note_and_shield_messages_answer_as_windows() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let make = |style: u32| {
        let hwnd = 0x900 + ctx.shared.borrow().gui.windows.len() as u32 * 4;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Button".into(), style: WS_CHILD | style, width: 50, height: 20, ..Default::default() });
        hwnd
    };
    let push = make(0);
    // BM_SETIMAGE answers the image before; BM_GETIMAGE the image, whatever the type asked.
    assert_eq!(button_proc(&ctx, &mut memory, push, BM_SETIMAGE, IMAGE_ICON, 0x11), 0);
    assert_eq!(button_proc(&ctx, &mut memory, push, BM_SETIMAGE, IMAGE_ICON, 0x22), 0x11);
    assert_eq!(button_proc(&ctx, &mut memory, push, BM_GETIMAGE, 0, 0), 0x22);
    assert_eq!(button_proc(&ctx, &mut memory, push, BM_SETIMAGE, 0, 0x33), 0x22);
    assert_eq!(button_proc(&ctx, &mut memory, push, BM_GETIMAGE, IMAGE_ICON, 0), 0x33);
    assert_eq!(button_proc(&ctx, &mut memory, push, BM_SETIMAGE, 7, 0x44), 0, "another type");
    assert_eq!(button_proc(&ctx, &mut memory, push, BM_GETIMAGE, 0, 0), 0x33);
    // The shield: the state before.
    assert_eq!(button_proc(&ctx, &mut memory, push, BCM_SETSHIELD, 0, 1), 0);
    assert_ne!(button_proc(&ctx, &mut memory, push, BCM_SETSHIELD, 0, 1), 0);
    let check = make(3);
    assert_eq!(button_proc(&ctx, &mut memory, check, BCM_SETSHIELD, 0, 1), 0);
    assert_eq!(button_proc(&ctx, &mut memory, check, BCM_SETSHIELD, 0, 1), 0, "a check box has none");
    // A note: a command link's only.
    let note: Vec<u8> = "A note under it\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes(0x5000, &note);
    assert_eq!(button_proc(&ctx, &mut memory, push, BCM_SETNOTE, 0, 0x5000), 0);
    assert_eq!(ctx.shared.borrow().last_error, 50);
    let link = make(0xE);
    let get = |memory: &mut Sparse, size: u32| {
        let _ = memory.write_u32(0x6000, size);
        let _ = memory.write_bytes(0x7000, &[b'#'; 80]);
        ctx.shared.borrow_mut().last_error = 0;
        let answer = button_proc(&ctx, memory, link, BCM_GETNOTE, 0x6000, 0x7000);
        let units: Vec<u16> = memory.read_bytes(0x7000, 80).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let text = String::from_utf16_lossy(&units[..units.iter().position(|u| *u == 0).unwrap_or(0)]);
        (answer, memory.read_u32(0x6000).unwrap(), ctx.shared.borrow().last_error, text)
    };
    assert_eq!(get(&mut memory, 40).0, 0);
    assert_eq!(get(&mut memory, 40).2, 87, "no note");
    assert_eq!(button_proc(&ctx, &mut memory, link, BCM_SETNOTE, 0, 0x5000), 1);
    assert_eq!(button_proc(&ctx, &mut memory, link, BCM_GETNOTELENGTH, 0, 0), 15);
    assert_eq!(get(&mut memory, 1), (0, 16, 122, String::new()));
    assert_eq!(get(&mut memory, 5), (0, 16, 122, "A no".into()));
    assert_eq!(get(&mut memory, 15), (0, 16, 122, "A note under i".into()));
    assert_eq!(get(&mut memory, 16), (1, 16, 0, "A note under it".into()));
    assert_eq!(get(&mut memory, 40), (1, 40, 0, "A note under it".into()));
    assert_eq!(button_proc(&ctx, &mut memory, link, BCM_SETNOTE, 0, 0), 1);
    assert_eq!(button_proc(&ctx, &mut memory, link, BCM_GETNOTELENGTH, 0, 0), 0);
    // BCM_SETIMAGELIST keeps the list, margins and alignment (64-bit layout).
    let _ = memory.write_u32(0x8000, 0xABC);
    let x64 = memory.ptr_size() == 8;
    let at = if x64 { 0x8008 } else { 0x8004 };
    for (i, v) in [1u32, 2, 3, 4, 2].iter().enumerate() {
        let _ = memory.write_u32(at + 4 * i as u32, *v);
    }
    assert_eq!(button_proc(&ctx, &mut memory, push, BCM_SETIMAGELIST, 0, 0x8000), 1);
    let kept = ctx.shared.borrow().gui.window(push).unwrap().control.button.list.unwrap();
    assert_eq!((kept.list, kept.margins, kept.align), (0xABC, [1, 2, 3, 4], 2));
    assert_eq!(button_proc(&ctx, &mut memory, push, BCM_GETIMAGELIST, 0, 0x9000), 1);
    assert_eq!(memory.read_u32(0x9000), Some(0xABC));
    assert_eq!(memory.read_u32(at - 0x8000 + 0x9000 + 16), Some(2));
}

/// #1907: the image of a BCM_SETIMAGELIST list a button draws
/// (`split1867.c` round 3, Server 2025 and 2022): enabled the first;
/// disabled, a list of one its image at half opacity (WinSCP's Login
/// button before a host is typed), of four, five or six the fourth
/// (PBS_DISABLED) as it is, of two or three none at all.
#[test]
fn a_disabled_button_draws_its_lists_one_image_at_half_opacity_or_the_fourth() {
    for count in 1..=6 {
        assert_eq!(super::button::list_image_for(count, false), Some((0, 255)), "{count} enabled");
    }
    let disabled: Vec<Option<(u32, u32)>> = (0..=6).map(|count| super::button::list_image_for(count, true)).collect();
    assert_eq!(disabled, [None, Some((0, 128)), None, None, Some((3, 255)), Some((3, 255)), Some((3, 255))]);
    assert_eq!(super::button::list_image_for(0, false), None, "an empty list");
}

/// #959: a command link's title and note break as DrawText's
/// DT_WORDBREAK without DT_EDITCONTROL: a word too wide whole on a
/// line of its own, the text's last word cut to the letters that fit.
#[test]
fn word_wrapped_extent_keeps_a_wide_word_whole_and_cuts_the_last() {
    let width = |t: &[u16]| segoe_width(t, 9, 14, 4);
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    assert_eq!(word_wrapped_extent(&width, &units("nnnnn mm nnnnnn"), 46), (45, 3), "nnnnnn cut to five letters");
    assert_eq!(word_wrapped_extent(&width, &units("nnnnn mm nnnnnn"), 44), (45, 3), "nnnnn whole");
    assert_eq!(word_wrapped_extent(&width, &units("nnnnn mm nnnnnn"), 50), (49, 3), "the blank after nnnnn");
    assert_eq!(word_wrapped_extent(&width, &units("nnnnnnnnnnnnnnnnnnnnnnnn"), 20), (18, 1));
    assert_eq!(word_wrapped_extent(&width, &units("nnnnnnnnnnnnnnnnnnnnnnnn"), 16), (216, 1), "not two letters: whole");
    assert_eq!(word_wrapped_extent(&width, &units("nnnnn mm"), 500), (77, 1));
}

#[test]
fn bcm_getidealsize_fits_a_button_to_its_label() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    if dejavu(&ctx).is_none() {
        return;
    }
    let button = |style: u32, title: &str, height: i32| {
        let hwnd = 0x900 + ctx.shared.borrow().gui.windows.len() as u32 * 4;
        let font = font_handle(&ctx, "DejaVu Sans", height);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Button".into(), style: WS_CHILD | style, title: title.into(), font, width: 50, height: 20, ..Default::default() });
        hwnd
    };
    const PLAIN: &str = "nnnnn mm nnnnnn";
    ctx.shared.borrow_mut().uxtheme.themed = true;
    // (style, at 16 pixels, at 24.)
    for (style, small, big) in [
        (0x0, (158, 27), (237, 36)),
        (0x1, (158, 27), (237, 36)),
        (0x3, (170, 21), (251, 30)),
        (0x2, (170, 21), (251, 30)),
        (0x9, (170, 21), (251, 30)),
        (0x3 | 0x1000, (176, 27), (257, 36)),
        (0x6, (50, 20), (50, 20)),
        (0x7, (50, 20), (50, 20)),
    ] {
        assert_eq!(button_ideal_size(&ctx, button(style, PLAIN, -16)), Some(small), "style {style:#x}");
        assert_eq!(button_ideal_size(&ctx, button(style, PLAIN, -24)), Some(big), "style {style:#x} at 24");
        assert_eq!(button_ideal_size(&ctx, button(style, "", -16)), Some((50, 20)), "style {style:#x} without a label");
    }
    // (The kerned label, where Uniscribe shapes the line: COMCTL's
    // `bcm_getidealsize_measures_a_kerned_label_as_dt_calcrect`.)
    assert_eq!(button_ideal_size(&ctx, button(0, "&nnnnn mm nnnnnn", -16)), Some((158, 27)), "the mnemonic's mark is not measured");
    // The message: the SIZE written, 1; version 5: nothing, 0.
    let push = button(0, PLAIN, -16);
    let size = 0x7_8000;
    memory.write_u32(size, 60);
    memory.write_u32(size + 4, 0);
    assert_eq!(button_proc(&ctx, &mut memory, push, BCM_GETIDEALSIZE, 0, size), 1);
    assert_eq!((memory.read_u32(size), memory.read_u32(size + 4)), (Some(158), Some(27)));
    assert_eq!(button_proc(&ctx, &mut memory, push, BCM_GETIDEALSIZE, 0, 0), 0, "no SIZE");
    ctx.shared.borrow_mut().uxtheme.themed = false;
    memory.write_u32(size, 60);
    memory.write_u32(size + 4, 0);
    assert_eq!(button_proc(&ctx, &mut memory, push, BCM_GETIDEALSIZE, 0, size), 0, "version 5");
    assert_eq!((memory.read_u32(size), memory.read_u32(size + 4)), (Some(60), Some(0)));
}

/// #908: every answer Windows' button gave BCM_GETIDEALSIZE in
/// `scripts/windows-oracle/taskdlg.c` (run 50481261240, the "ideal"
/// lines of testdata/button-ideal-windows.txt), replayed: push
/// buttons, check boxes, radio buttons, push-like ones and split
/// buttons, with and without BS_MULTILINE, six labels, thirty widths
/// given, heights given, and two fonts. (The lines of buttons with
/// images and of command links: the tests of #959 below.)
#[test]
fn bcm_getidealsize_answers_what_windows_measured() {
    let ctx = ApiContext::default();
    if dejavu(&ctx).is_none() {
        return;
    }
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let button = |style: u32, title: &str, height: i32, size: (i32, i32)| {
        let hwnd = 0x900 + ctx.shared.borrow().gui.windows.len() as u32 * 4;
        let font = font_handle(&ctx, "DejaVu Sans", height);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Button".into(), style: WS_CHILD | style, title: title.into(), font, width: size.0, height: size.1, ..Default::default() });
        hwnd
    };
    let style_of = |kind: &str| -> Option<u32> {
        let (kind, multiline) = match kind.strip_suffix(" multiline") {
            Some(kind) => (kind, BS_MULTILINE),
            None => (kind, 0),
        };
        Some(multiline
            | match kind {
                "push" => 0x0,
                "default push" => 0x1,
                "check box" => 0x3,
                "radio" => 0x9,
                "push-like check" => 0x3 | 0x1000,
                "split" => 0xC,
                "default split" => 0xD,
                "3-state" => 0x6,
                "group" => 0x7,
                _ => return None,
            })
    };
    // "60:58x84" or "60,500:58x84(1)": the SIZE given and the answer.
    let answer = |token: &str| -> Option<((i32, i32), (i32, i32))> {
        let (given, size) = token.split_once(':')?;
        let size = size.split('(').next()?;
        let (w, h) = size.split_once('x')?;
        let given = match given.split_once(',') {
            Some((cx, cy)) => (cx.parse().ok()?, cy.parse().ok()?),
            None => (given.parse().ok()?, 0),
        };
        Some((given, (w.parse().ok()?, h.parse().ok()?)))
    };
    let mut checked = 0;
    for line in include_str!("../testdata/button-ideal-windows.txt").lines() {
        let Some(rest) = line.strip_prefix("ideal ") else { continue };
        let (head, answers) = match rest.split_once("\":") {
            Some((head, answers)) => (format!("{head}\""), answers),
            None => match rest.split_once(':') {
                Some((head, answers)) => (head.to_string(), answers),
                None => continue,
            },
        };
        // "more KIND, N pixels" or "KIND "LABEL"".
        let (kind, label, height) = if let Some(more) = head.strip_prefix("more ") {
            let Some((kind, pixels)) = more.split_once(", ") else { continue };
            (kind.to_string(), "nnnnn mm nnnnnn".to_string(), if pixels.starts_with("24") { -24 } else { -16 })
        } else {
            let Some((kind, label)) = head.split_once(" \"") else { continue };
            (kind.to_string(), label.trim_end_matches('"').replace("\\n", "\n"), -16)
        };
        let Some(style) = style_of(&kind) else { continue };
        let mut parts = answers.split(';');
        let hwnd = button(style, &label, height, (50, 20));
        for token in parts.next().unwrap_or("").split_whitespace() {
            let Some((given, size)) = answer(token) else { continue };
            assert_eq!(button_ideal_size_given(&ctx, hwnd, given), Some(size), "{kind} \"{label}\" at {height}, given {given:?}");
            checked += 1;
        }
        // "cy 500 given: 60:WxH 0:WxH" and "the button 300 x 90: 0:WxH 60:WxH".
        for (part, cy, own) in [(parts.next(), 500, (50, 20)), (parts.next(), 0, (300, 90))] {
            let Some(part) = part.filter(|p| p.contains("cy 500 given") || p.contains("the button 300 x 90")) else { continue };
            let hwnd = button(style, &label, height, own);
            for token in part.rsplit(": ").next().unwrap_or("").split_whitespace() {
                let Some(((cx, _), size)) = answer(token) else { continue };
                assert_eq!(button_ideal_size_given(&ctx, hwnd, (cx, cy)), Some(size), "{kind} \"{label}\", given {cx} x {cy}, the button {own:?}");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 2012, "the answers replayed");
}

/// #908: the lines a label is broken into, as Windows' DrawText
/// measures them (`wrapped_extent`), every character 10 wide but
/// "m" 15 and a blank 5 (DejaVu Sans 16's "n", "m" and blank).
#[test]
fn a_label_is_broken_into_lines_as_drawtext_breaks_it() {
    let width = |piece: &[u16]| piece.iter().map(|&u| if u == u16::from(b'm') { 15 } else if u == u16::from(b' ') { 5 } else { 10 }).sum::<i32>();
    let units: Vec<u16> = "nnnnn mm nnnnnn".encode_utf16().collect();
    let broken = |room: i32| wrapped_extent(&width, &units, room);
    assert_eq!(broken(i32::MAX), (150, 1));
    assert_eq!(broken(149), (90, 2), "the blank after the first line's last word counts");
    assert_eq!(broken(87), (85, 2), "unless it does not fit");
    assert_eq!(broken(62), (60, 3));
    assert_eq!(broken(48), (45, 4), "what is left of a word cut goes on with the next: nnnn, n mm, nnnn, nn");
    assert_eq!(broken(32), (30, 5));
    assert_eq!(broken(1), (15, 13), "a character a line at least");
    let two: Vec<u16> = "one\r\ntwo".encode_utf16().collect();
    assert_eq!(wrapped_extent(&width, &two, i32::MAX), (30, 2), "a line feed ends a line");
}

/// #1399: DrawText's DT_CALCRECT with DT_WORDBREAK | DT_EDITCONTROL
/// (`wrapped_extent`) and with DT_CENTER | DT_NOPREFIX as well
/// (`centered_wrapped_extent`), replayed from Windows Server 2025
/// (`lv1066.c` round lv1399, run 51094828104, Server 2022 the same;
/// `testdata/drawtext1399-windows.txt`): nine texts in Segoe UI 9 and
/// Tahoma 8 in widths 20 to 80, each line's width and height, with the
/// characters' widths Windows measured ("ext" lines). A line broken at
/// a blank counts the blank when it fits, but not with DT_CENTER; a
/// blank that ends the text never starts a line.
#[test]
fn drawtext_breaks_lines_as_on_windows() {
    const ORACLE: &str = include_str!("../testdata/drawtext1399-windows.txt");
    let mut advances: Vec<(&str, char, i32)> = Vec::new();
    let (mut checked, mut wrong) = (0, Vec::new());
    for line in ORACLE.lines() {
        let (head, rest) = line.split_once(" \"").unwrap();
        let (text, cells) = rest.split_once("\" ").unwrap();
        let mut words = head.split(' ');
        let (kind, font) = (words.next().unwrap(), words.next().unwrap());
        if kind == "ext" {
            let ext: Vec<i32> = cells.split(' ').map(|x| x.parse().unwrap()).collect();
            for (i, c) in text.chars().enumerate() {
                advances.push((font, c, ext[i] - if i == 0 { 0 } else { ext[i - 1] }));
            }
            continue;
        }
        let centered = words.next().unwrap().contains("|C|");
        let width = |piece: &[u16]| piece.iter().map(|&u| advances.iter().find(|(f, c, _)| *f == font && *c as u32 == u32::from(u)).unwrap().2).sum::<i32>();
        let units: Vec<u16> = text.encode_utf16().collect();
        let line_height = if font == "segoe9" { 15 } else { 13 };
        for cell in cells.split(' ') {
            let (room, rect) = cell.split_once(':').unwrap();
            let rect: Vec<i32> = rect.split(',').map(|x| x.parse().unwrap()).collect();
            let room: i32 = room.parse().unwrap();
            let ours = if centered { centered_wrapped_extent(&width, &units, room) } else { wrapped_extent(&width, &units, room) };
            checked += 1;
            if ours != (rect[1] - rect[0], rect[2] / line_height) {
                wrong.push(format!("{line:.40} in {room}: OTW {ours:?}, Windows {rect:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 36 * 61);
}

/// #1399: the blank after a broken line, and the one that ends the
/// text, every character 10 wide but the blank 5.
#[test]
fn a_centered_line_broken_at_a_blank_leaves_the_blank_out() {
    let width = |piece: &[u16]| piece.iter().map(|&u| if u == u16::from(b' ') { 5 } else { 10 }).sum::<i32>();
    let text: Vec<u16> = "nnnn n".encode_utf16().collect();
    assert_eq!(wrapped_extent(&width, &text, 50), (45, 2), "nnnn and its blank");
    assert_eq!(centered_wrapped_extent(&width, &text, 50), (40, 2), "nnnn alone");
    assert_eq!(centered_wrapped_extent(&width, &text, 55), (55, 1));
    let trailing: Vec<u16> = "nnnn n ".encode_utf16().collect();
    for room in [55, 56, 59] {
        assert_eq!(wrapped_extent(&width, &trailing, room), (55, 1), "the last blank hangs in {room}");
        assert_eq!(centered_wrapped_extent(&width, &trailing, room), (55, 1), "the last blank hangs in {room}");
    }
    assert_eq!(centered_wrapped_extent(&width, &trailing, 60), (60, 1), "and counts where it fits");
    assert_eq!(centered_wrapped_extent(&width, &trailing, 50), (40, 2), "the n and its blank on the second line");
}

/// In a themed program a button shows the pointer over it (PBS_HOT,
/// CBS_UNCHECKEDHOT, #488): WM_MOUSEMOVE turns it hot and asks for
/// WM_MOUSELEAVE, which turns it back. Classic and disabled buttons
/// do not.
#[test]
fn themed_buttons_show_the_pointer_over_them() {
    use crate::win32::uxtheme::look;
    for (themed, disabled) in [(true, false), (false, false), (true, true)] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let mut memory = Sparse::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 200, height: 100, ..Default::default() });
        for (hwnd, style, y) in [(0x30, 0, 10), (0x31, 3, 50)] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                hwnd,
                parent: 0x20,
                class: "Button".into(),
                style: WS_CHILD | WS_VISIBLE | style,
                x: 10,
                y,
                width: 75,
                height: if style == 0 { 23 } else { 15 },
                visible: true,
                disabled,
                ..Default::default()
            });
        }
        let hot = |ctx: &ApiContext, hwnd: u32| ctx.shared.borrow().gui.window(hwnd).unwrap().control.hot;
        let paint = |ctx: &ApiContext, memory: &mut Sparse| {
            let hdc = crate::win32::user::dispatch(ctx, memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[0x30], 0).unwrap().value;
            paint_button(ctx, memory, 0x30, hdc);
            paint_button(ctx, memory, 0x31, hdc);
            let shared = ctx.shared.borrow();
            let s = shared.gdi.surfaces.get(&0x20).unwrap();
            (s.get(10 + 37, 10 + 11), s.get(10, 50 + 8), s.get(10 + 6, 50 + 8))
        };
        let leave = |ctx: &ApiContext, memory: &mut Sparse, hwnd: u32| {
            button_proc(ctx, memory, hwnd, crate::win32::user::WM_MOUSELEAVE, 0, 0);
        };
        button_proc(&ctx, &mut memory, 0x30, WM_MOUSEMOVE, 0, make_long(5, 5));
        assert_eq!(hot(&ctx, 0x30), themed && !disabled, "themed {themed} disabled {disabled}");
        if !(themed && !disabled) {
            assert_eq!(ctx.shared.borrow().gui.mouse_leave, 0);
            continue;
        }
        assert_eq!(ctx.shared.borrow().gui.mouse_leave, 0x30, "WM_MOUSELEAVE asked for");
        let (face, _, _) = paint(&ctx, &mut memory);
        assert_eq!(face, Some(look::FACE_HOT), "PBS_HOT");
        leave(&ctx, &mut memory, 0x30);
        assert!(!hot(&ctx, 0x30));
        let (face, _, _) = paint(&ctx, &mut memory);
        assert_eq!(face, Some(look::FACE));
        // A check box: its box's outline in the accent while hot.
        button_proc(&ctx, &mut memory, 0x31, WM_MOUSEMOVE, 0, make_long(5, 5));
        assert!(hot(&ctx, 0x31));
        let (_, outline, inside) = paint(&ctx, &mut memory);
        assert_eq!((outline, inside), (Some(crate::win32::theme::accent()), Some(look::FIELD)), "CBS_UNCHECKEDHOT");
        leave(&ctx, &mut memory, 0x31);
        let (_, outline, _) = paint(&ctx, &mut memory);
        assert_eq!(outline, Some(look::LINE));
    }
}

/// #1051: with high contrast on, a themed program's buttons are
/// classic, in the scheme's colours (Windows has no theme then); off,
/// the theme's again.
#[test]
fn high_contrast_draws_a_themed_programs_buttons_classic() {
    use crate::win32::{access, uxtheme::look};
    for on in [true, false] {
        access::set(access::current().with_high_contrast(on));
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let mut memory = Sparse::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 200, height: 100, ..Default::default() });
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, parent: 0x20, class: "Button".into(), style: WS_CHILD | WS_VISIBLE, x: 10, y: 10, width: 75, height: 23, visible: true, ..Default::default() });
        let hdc = crate::win32::user::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[0x30], 0).unwrap().value;
        paint_button(&ctx, &mut memory, 0x30, hdc);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.surfaces.get(&0x20).unwrap();
        if on {
            assert_eq!(s.get(10 + 37, 10 + 11), Some(sys_color(15)), "the scheme's face");
            assert_eq!(sys_color(15), 0x000000, "High Contrast Black's");
        } else {
            assert_eq!(s.get(10 + 37, 10 + 11), Some(look::FACE), "the theme's face");
        }
    }
}

#[test]
fn a_themed_program_draws_its_buttons_and_check_boxes_through_the_theme() {
    // A program using comctl32 6 (#480): push buttons, check boxes and
    // radio buttons take the built-in visual style; others stay classic.
    use crate::win32::uxtheme::look;
    for themed in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let mut memory = Sparse::default();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 200, height: 100, ..Default::default() });
        for (hwnd, style, y) in [(0x30, 0, 10), (0x31, 3, 50), (0x32, 9, 70)] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                hwnd,
                parent: 0x20,
                class: "Button".into(),
                style: WS_CHILD | WS_VISIBLE | style,
                x: 10,
                y,
                width: 75,
                height: if style == 0 { 23 } else { 15 },
                visible: true,
                ..Default::default()
            });
        }
        for (hwnd, check) in [(0x31, 1), (0x32, 1)] {
            ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().control.check = check;
        }
        let hdc = crate::win32::user::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[0x30], 0).unwrap().value;
        for hwnd in [0x30, 0x31, 0x32] {
            paint_button(&ctx, &mut memory, hwnd, hdc);
        }
        let shared = ctx.shared.borrow();
        let s = shared.gdi.surfaces.get(&0x20).unwrap();
        if themed {
            assert_eq!(s.get(10 + 37, 10 + 11), Some(look::FACE), "the button's face");
            assert_eq!(s.get(10 + 37, 10), Some(look::LINE), "its outline");
            assert_eq!(s.get(10, 10), Some(sys_color(15)), "its rounded corner shows the background");
            // The check box's and radio button's boxes, checked.
            assert_eq!(s.get(10 + 1, 50 + 2), Some(crate::win32::theme::accent_strong()));
            assert_eq!(s.get(10 + 6, 70 + 1), Some(crate::win32::theme::accent_strong()), "the ring");
        } else {
            assert_eq!(s.get(10 + 37, 10 + 11), Some(sys_color(15)), "classic");
            assert_eq!(s.get(10, 50 + 2), Some(0x7A7A7A), "a classic box's outline");
        }
    }
    assert_eq!(themed_push_state(true, true, true, true), 4);
    assert_eq!(themed_push_state(false, true, true, true), 3);
    assert_eq!(themed_push_state(false, false, true, true), 2, "hot");
    assert_eq!(themed_push_state(false, false, true, false), 5);
    assert_eq!(themed_push_state(false, false, false, false), 1);
    assert_eq!(themed_check_state(0, false, false, false, false), 1);
    assert_eq!(themed_check_state(0, false, false, false, true), 2, "unchecked hot");
    assert_eq!(themed_check_state(1, false, false, true, true), 6, "checked hot");
    assert_eq!(themed_check_state(1, true, false, false, true), 7);
    assert_eq!(themed_check_state(2, false, true, false, true), 12, "mixed, disabled");
    assert_eq!(themed_check_state(2, false, false, true, false), 5, "a radio button has no mixed state");
}
