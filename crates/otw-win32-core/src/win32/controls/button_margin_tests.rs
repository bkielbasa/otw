//! BCM_SETTEXTMARGIN and BCM_GETTEXTMARGIN of the BUTTON control
//! (#2091), replaying `testdata/btn2091-windows.txt` (`btn2091.c`, run
//! 51727201657, Windows Server 2025, comctl32 6 and 5, x86 and x64 the
//! same): the margins 1 on each side as created, both messages' answers
//! with and without a RECT, what BCM_GETIDEALSIZE adds, and that the
//! label's place does not follow them. The RECT is read and written whole
//! for a 64-bit program (its pointer above 4 GiB, its low half under
//! 0x10000).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::*;
use super::*;
use crate::win32::nt6::testing::High;

const DATA: &str = include_str!("../testdata/btn2091-windows.txt");
const HEAP: u64 = 0x8_0000_0000;

fn style_of(kind: &str) -> u32 {
    match kind {
        "push" => 0,
        "defpush" => 1,
        "check" => 3,
        "radio" => 9,
        "3state" => 5,
        "group" => 7,
        "split" => 0xC,
        "defsplit" => 0xD,
        "link" => 0xE,
        "deflink" => 0xF,
        "pushlike" => 3 | 0x1000,
        "owner" => 0xB,
        "icon" => 0x40,
        other => panic!("no style for {other}"),
    }
}

fn button(ctx: &ApiContext, style: u32, title: &str, font: u32) -> u32 {
    let hwnd = 0x900 + ctx.shared.borrow().gui.windows.len() as u32 * 4;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Button".into(), style: WS_CHILD | style, title: title.into(), font, width: 150, height: 40, ..Default::default() });
    hwnd
}

fn four(text: &str) -> [i32; 4] {
    let v: Vec<i32> = text.split(',').map(|n| n.parse().unwrap()).collect();
    [v[0], v[1], v[2], v[3]]
}

/// "ret=1 rect=a,b,c,d" at the end of a line, or its `n`th such pair.
fn answer(text: &str, key: &str) -> (u32, [i32; 4]) {
    let rest = text.split(key).nth(1).unwrap_or_else(|| panic!("{key} in {text}"));
    let ret = rest.trim_start_matches("ret=").split(' ').next().unwrap().parse().unwrap();
    let rect = four(rest.split("rect=").nth(1).unwrap().split(' ').next().unwrap());
    (ret, rect)
}

/// Every line of the `defaults` part: both messages' answers, per style.
/// `send(style, msg, rect)`: a message to the style's window (message 0:
/// make it new), the RECT at the pointer given or none.
fn replay_defaults(mut send: impl FnMut(u32, u32, Option<[i32; 4]>) -> (u32, [i32; 4])) {
    let mut checked = 0;
    for line in DATA.lines() {
        let Some((kind, rest)) = line.split_once(' ') else { continue };
        if !matches!(kind, "push" | "defpush" | "check" | "radio" | "3state" | "group" | "split" | "defsplit" | "link" | "deflink" | "pushlike" | "owner" | "icon") {
            continue;
        }
        let style = style_of(kind);
        if rest.starts_with("get ret=") {
            // (The first line of a style: a new window.)
            send(style, 0, None);
            let (ret, rect) = answer(rest, "get ");
            assert_eq!(send(style, 0x1605, Some([-1, -2, -3, -4])), (ret, rect), "{line}");
            checked += 1;
        } else if rest.starts_with("get wparam5 ") {
            let (ret, rect) = answer(rest, "wparam5 ");
            assert_eq!(send(style, 0x1605, Some([7; 4])), (ret, rect), "{line}");
            checked += 1;
        } else if rest == "get null ret=0" || rest == "set null ret=0" {
            let msg = if rest.starts_with("get") { 0x1605 } else { 0x1604 };
            assert_eq!(send(style, msg, None).0, 0, "{line}");
            checked += 1;
        } else if let Some(set) = rest.strip_prefix("set ") {
            // "set 3,5,11,13 ret=1 get ret=1 rect=3,5,11,13" and the
            // "wparam9" one with -4,-6,0,100000.
            let given = four(set.split(' ').next().unwrap());
            let (set_ret, _) = (set.split("ret=").nth(1).unwrap().split(' ').next().unwrap().parse::<u32>().unwrap(), ());
            let (get_ret, rect) = answer(set, "get ");
            assert_eq!(send(style, 0x1604, Some(given)).0, set_ret, "{line}");
            assert_eq!(send(style, 0x1605, Some([0; 4])), (get_ret, rect), "{line}");
            checked += 1;
        }
    }
    assert!(checked >= 13 * 5, "{checked} lines replayed");
}

/// The 32-bit program's: the RECT at a low address.
#[test]
fn text_margins_of_a_32_bit_program_answer_as_windows() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let mut memory = Sparse::default();
    let mut windows = std::collections::BTreeMap::new();
    replay_defaults(|style, msg, rect| {
        if msg == 0 {
            windows.insert(style, button(&ctx, style, "Hello", 0));
            return (0, [0; 4]);
        }
        let at = 0x6000;
        for (i, v) in rect.unwrap_or_default().iter().enumerate() {
            let _ = memory.write_u32(at + 4 * i as u32, *v as u32);
        }
        let hwnd = windows[&style];
        let ret = button_proc(&ctx, &mut memory, hwnd, msg, 0, if rect.is_some() { at } else { 0 });
        (ret, [0, 1, 2, 3].map(|i| memory.read_u32(at + 4 * i).unwrap() as i32))
    });
}

/// The 64-bit program's: the RECT at 0x8_0000_1000 and up, read and
/// written whole.
#[test]
fn text_margins_of_a_64_bit_program_above_4_gib_are_whole() {
    let ctx = unicode_ctx();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let mut m = High::new();
    let mut windows = std::collections::BTreeMap::new();
    replay_defaults(|style, msg, rect| {
        if msg == 0 {
            windows.insert(style, button(&ctx, style, "Hello", 0));
            return (0, [0; 4]);
        }
        let hwnd = windows[&style];
        let at = HEAP + 0x1000;
        m.write_bytes_at(at, &rect.unwrap_or_default().iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        let lparam = if rect.is_some() { at } else { 0 };
        let ret = crate::win32::x64::with_whole(&ctx, &[u64::from(msg), 0, lparam], || button_proc(&ctx, &mut m, hwnd, msg, 0, lparam as u32));
        let back: Vec<i32> = m.read_bytes_at(at, 16).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect();
        (ret, [back[0], back[1], back[2], back[3]])
    });
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// Version 5's button knows neither message: 0, the RECT as it was.
#[test]
fn an_unthemed_button_answers_neither_message() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let push = button(&ctx, 0, "Hello", 0);
    for (i, v) in [-1i32, -2, -3, -4].iter().enumerate() {
        let _ = memory.write_u32(0x6000 + 4 * i as u32, *v as u32);
    }
    assert_eq!(button_proc(&ctx, &mut memory, push, 0x1605, 0, 0x6000), 0);
    assert_eq!(memory.read_u32(0x6000), Some(-1i32 as u32), "the RECT left alone");
    for (i, v) in [3i32, 5, 11, 13].iter().enumerate() {
        let _ = memory.write_u32(0x6000 + 4 * i as u32, *v as u32);
    }
    assert_eq!(button_proc(&ctx, &mut memory, push, 0x1604, 0, 0x6000), 0);
    assert_eq!(ctx.shared.borrow().gui.window(push).unwrap().control.button.text_margin, None, "nothing kept");
}

/// BCM_GETIDEALSIZE: what the margins add to the size they replace the
/// default 1 on each side of, case by case, as the lines "CASE
/// margins=l,t,r,b ideal(w,0) ret=1 size=cx,cy" give them (Windows'
/// own sizes are in Segoe UI; the added amounts are what is compared).
#[test]
fn ideal_size_follows_the_text_margins_as_windows() {
    let ctx = ApiContext::default();
    let Some((font, _)) = dejavu(&ctx) else { return };
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let mut memory = Sparse::default();
    let mut base: std::collections::BTreeMap<String, (i32, i32)> = Default::default();
    let mut ours: std::collections::BTreeMap<String, (i32, i32)> = Default::default();
    let mut checked = 0;
    let mut windows: std::collections::BTreeMap<String, u32> = Default::default();
    for line in DATA.lines() {
        let Some((case, rest)) = line.split_once(" margins=") else { continue };
        if !rest.contains("ideal(") {
            continue;
        }
        let margins = four(rest.split(' ').next().unwrap());
        let given: i32 = rest.split("ideal(").nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
        let size = rest.split("size=").nth(1).unwrap().split_once(',').map(|(w, h)| (w.parse::<i32>().unwrap(), h.parse::<i32>().unwrap())).unwrap();
        let (style, title) = match case {
            "push-text" | "push-image" | "notext" => (0, if case == "notext" { "" } else { "Hello" }),
            "push-2lines" => (0, "Hello\nWorld"),
            "push-wrap60" => (BS_MULTILINE, "Hello wide world of text"),
            "check" => (3, "Hello"),
            "radio" => (9, "Hello"),
            "group" => (7, "Hello"),
            "split" => (0xC, "Hello"),
            "link" => (0xE, "Hello"),
            other => panic!("{other}"),
        };
        let hwnd = *windows.entry(case.into()).or_insert_with(|| {
            let hwnd = button(&ctx, style, title, font);
            if case == "push-image" {
                ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().control.button.list = Some(crate::win32::ButtonImageList { list: 1, size: (16, 16), margins: [0; 4], align: 0 });
            }
            hwnd
        });
        // The first line of a case has the margins unset.
        let first = !base.contains_key(case);
        if !first {
            for (i, v) in margins.iter().enumerate() {
                let _ = memory.write_u32(0x6000 + 4 * i as u32, *v as u32);
            }
            assert_eq!(button_proc(&ctx, &mut memory, hwnd, 0x1604, 0, 0x6000), 1, "{line}");
        }
        let _ = memory.write_u32(0x7000, given as u32);
        let _ = memory.write_u32(0x7004, 0);
        assert_eq!(button_proc(&ctx, &mut memory, hwnd, BCM_GETIDEALSIZE, 0, 0x7000), 1, "{line}");
        let got = (memory.read_u32(0x7000).unwrap() as i32, memory.read_u32(0x7004).unwrap() as i32);
        if first {
            base.insert(case.into(), size);
            ours.insert(case.into(), got);
            continue;
        }
        let (wb, ob) = (base[case], ours[case]);
        match case {
            // No label, a group box and a command link: not the margins'.
            "notext" | "group" | "link" => assert_eq!(got, ob, "{line}"),
            // (A wrapped label's lines depend on the font: its extreme only.)
            "push-wrap60" => {
                if margins == [50, 50, 50, 50] {
                    assert_eq!(got, (60, 6), "{line}");
                    assert_eq!(size, (60, 6));
                }
            }
            // (With an image list the default's height is the image's 22
            // in Windows' Segoe UI line of 13, the label's 27 in ours:
            // the widths are compared, and the height where it is the
            // label's: 79 is 21 and 58 either way.)
            "push-image" => {
                assert_eq!(got.0 - ob.0, size.0 - wb.0, "{line}");
                if margins[1] + margins[3] >= 20 {
                    assert_eq!(got.1, size.1 + 6, "{line}: the label's 19 + 6 + the margins");
                }
                checked += 1;
            }
            _ => {
                assert_eq!((got.0 - ob.0, got.1 - ob.1), (size.0 - wb.0, size.1 - wb.1), "{line}");
                checked += 1;
            }
        }
    }
    assert!(checked >= 40, "{checked} lines replayed");
}

/// The label stays where it was with any margins (every "ink=" line of
/// a style and alignment is the same whatever the margins): the paint
/// is the same with margins set.
#[test]
fn the_labels_place_ignores_the_text_margins() {
    for line_group in ["push left top", "push center vcenter", "check right bottom"] {
        let inks: Vec<&str> = DATA.lines().filter(|l| l.starts_with(line_group)).filter_map(|l| l.split("ink=").nth(1)).collect();
        assert!(inks.len() >= 6 && inks.iter().all(|i| *i == inks[0]), "{line_group}: {inks:?}");
    }
    let ctx = ApiContext::default();
    let Some((font, _)) = dejavu(&ctx) else { return };
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let mut memory = Sparse::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 200, height: 100, ..Default::default() });
    let hwnd = 0x30;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        parent: 0x20,
        class: "Button".into(),
        style: WS_CHILD | WS_VISIBLE | 0x100,
        title: "Hello".into(),
        font,
        x: 10,
        y: 10,
        width: 120,
        height: 50,
        visible: true,
        ..Default::default()
    });
    let paint = |ctx: &ApiContext, memory: &mut Sparse| {
        let hdc = crate::win32::user::dispatch(ctx, memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[hwnd], 0).unwrap().value;
        paint_button(ctx, memory, hwnd, hdc);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.surfaces.get(&0x20).unwrap();
        (0..50).flat_map(|y| (0..120).map(move |x| (x, y))).map(|(x, y)| s.get(10 + x, 10 + y)).collect::<Vec<_>>()
    };
    let before = paint(&ctx, &mut memory);
    for (i, v) in [30i32, 20, 40, 10].iter().enumerate() {
        let _ = memory.write_u32(0x6000 + 4 * i as u32, *v as u32);
    }
    assert_eq!(button_proc(&ctx, &mut memory, hwnd, 0x1604, 0, 0x6000), 1);
    assert!(paint(&ctx, &mut memory) == before, "the margins moved the label");
}
