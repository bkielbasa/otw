//! Tests of the widths a toolbar's BTNS_AUTOSIZE buttons keep, version 6's labels after WM_SETFONT and the large standard images, replayed from Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{add_buttons, font, item_rect, labelled_toolbar, size_of_buttons};

type Memory = crate::win32::nt6::testing::Sparse;

/// TB_GETBUTTONSIZE, and each button's rectangle and TBIF_SIZE width.
type Seen = ((i32, i32), Vec<(Rect, i32)>);

fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect()
}

fn parse(rest: &str) -> Seen {
    let mut parts = rest.split("; ");
    let n = numbers(parts.next().unwrap());
    ((n[0], n[1]), parts.map(numbers).map(|n| (Rect::new(n[1], n[2], n[3], n[4]), n[5])).collect())
}

fn seen(ctx: &ApiContext, memory: &mut Memory, hwnd: u32) -> Seen {
    let count = toolbar_proc(ctx, memory, hwnd, 0x418, 0, 0);
    let buttons = (0..count.min(6))
        .map(|i| {
            let view = crate::win32::x64::View::new(memory, &TBBUTTONINFO, 0x2_4000);
            view.set(memory, 1, 0x8000_0040);
            view.set(memory, 6, 0xFFFF);
            toolbar_proc(ctx, memory, hwnd, 0x43F, i, 0x2_4000);
            (item_rect(ctx, memory, hwnd, i), view.get32(memory, 6) as i32)
        })
        .collect();
    (size_of_buttons(ctx, memory, hwnd), buttons)
}

/// TB_SETBUTTONINFOW of button `index` (TBIF_BYINDEX and `mask`).
fn set_info(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, index: u32, mask: u32, image: i32, style: u8, cx: u32, text: &str) {
    let view = crate::win32::x64::View::new(memory, &TBBUTTONINFO, 0x2_4000);
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide(memory, 0x2_5000, &units, true);
    for (field, value) in [(1, 0x8000_0000 | mask), (3, image as u32), (5, style as u32), (6, cx), (8, 0x2_5000)] {
        view.set(memory, field, value);
    }
    assert_eq!(toolbar_proc(ctx, memory, hwnd, 0x440, index, 0x2_4000), 1, "TB_SETBUTTONINFOW");
}

/// "First", "Second" and "Ab" BTNS_AUTOSIZE, "Pl" not, as tb1086.c's.
fn four_buttons(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, labels: bool) {
    let text = |t: &'static str| if labels { t } else { "" };
    add_buttons(ctx, memory, hwnd, &[(0, 1, BTNS_AUTOSIZE, text("First")), (1, 2, BTNS_AUTOSIZE, text("Second")), (2, 3, BTNS_AUTOSIZE, text("Ab")), (0, 4, 0, text("Pl"))]);
}

struct Fonts {
    f16: u32,
    f24: u32,
    big: u32,
    small: u32,
}

/// One of tb1086.c's messages.
fn act(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, f: &Fonts, action: &str, labels: bool) {
    let send = |memory: &mut Memory, msg: u32, wparam: u32, lparam: u32| toolbar_proc(ctx, memory, hwnd, msg, wparam, lparam);
    let new = if labels { "New" } else { "" };
    match action {
        "nothing" => {}
        "TB_SETBITMAPSIZE 32 x 32" => drop(send(memory, 0x420, 0, 32 | 32 << 16)),
        "TB_SETBITMAPSIZE 20 x 20" => drop(send(memory, 0x420, 0, 20 | 20 << 16)),
        "TB_SETBUTTONSIZE 60 x 40" => drop(send(memory, 0x41F, 0, 60 | 40 << 16)),
        "TB_SETPADDING 20 x 10" => drop(send(memory, 0x457, 0, 20 | 10 << 16)),
        "WM_SETFONT DejaVu Sans 24" => drop(send(memory, user::WM_SETFONT, f.f24, 0)),
        "WM_SETFONT DejaVu Sans 16" => drop(send(memory, user::WM_SETFONT, f.f16, 0)),
        "TB_SETBUTTONINFO button 0 TBIF_TEXT Longer label" => set_info(ctx, memory, hwnd, 0, 0x2, 0, 0, 0, "Longer label"),
        "TB_SETBUTTONINFO button 0 TBIF_IMAGE I_IMAGENONE" => set_info(ctx, memory, hwnd, 0, 0x1, I_IMAGENONE, 0, 0, ""),
        "TB_SETBUTTONINFO button 0 TBIF_IMAGE 1" => set_info(ctx, memory, hwnd, 0, 0x1, 1, 0, 0, ""),
        "TB_SETBUTTONINFO button 0 TBIF_STYLE BTNS_BUTTON" => set_info(ctx, memory, hwnd, 0, 0x8, 0, 0, 0, ""),
        "TB_SETBUTTONINFO button 3 TBIF_STYLE BTNS_AUTOSIZE" => set_info(ctx, memory, hwnd, 3, 0x8, 0, BTNS_AUTOSIZE, 0, ""),
        "TB_SETBUTTONINFO button 0 TBIF_STYLE BTNS_AUTOSIZE BTNS_CHECK" => set_info(ctx, memory, hwnd, 0, 0x8, 0, BTNS_AUTOSIZE | 0x2, 0, ""),
        "TB_SETBUTTONINFO button 0 TBIF_SIZE 50" => set_info(ctx, memory, hwnd, 0, 0x40, 0, 0, 50, ""),
        "TB_SETBUTTONINFO button 0 TBIF_SIZE 50 then 0" => {
            set_info(ctx, memory, hwnd, 0, 0x40, 0, 0, 50, "");
            set_info(ctx, memory, hwnd, 0, 0x40, 0, 0, 0, "");
        }
        "TB_SETBUTTONINFO button 3 TBIF_SIZE 50" => set_info(ctx, memory, hwnd, 3, 0x40, 0, 0, 50, ""),
        "TB_ADDBUTTONS New BTNS_AUTOSIZE" => add_buttons(ctx, memory, hwnd, &[(1, 9, BTNS_AUTOSIZE, new)]),
        "TB_INSERTBUTTON 0 New" => {
            let units: Vec<u16> = new.encode_utf16().collect();
            unicode::write_wide(memory, 0x2_5000, &units, true);
            let string = if labels { 0x2_5000 } else { u32::MAX };
            crate::win32::x64::write_struct(memory, &TBBUTTON, 0x2_2000, &[1, 9, TBSTATE_ENABLED as u32, 0, 0, 0, string]);
            assert_eq!(toolbar_proc(ctx, memory, hwnd, 0x443, 0, 0x2_2000), 1, "TB_INSERTBUTTONW");
        }
        "TB_DELETEBUTTON 3" => drop(send(memory, 0x416, 3, 0)),
        "TB_SETMAXTEXTROWS 0" => drop(send(memory, 0x43C, 0, 0)),
        "TB_SETMAXTEXTROWS 0 then 1" => {
            send(memory, 0x43C, 0, 0);
            send(memory, 0x43C, 1, 0);
        }
        "TB_SETBUTTONWIDTH 10..20" => drop(send(memory, 0x43B, 0, 10 | 20 << 16)),
        "TB_SETEXTENDEDSTYLE TBSTYLE_EX_MIXEDBUTTONS" => drop(send(memory, 0x454, 0, TBSTYLE_EX_MIXEDBUTTONS)),
        "TB_SETEXTENDEDSTYLE TBSTYLE_EX_DRAWDDARROWS" => drop(send(memory, 0x454, 0, TBSTYLE_EX_DRAWDDARROWS)),
        "TB_SETSTYLE TBSTYLE_LIST changed" => {
            let style = send(memory, 0x439, 0, 0);
            send(memory, 0x438, 0, style ^ TBSTYLE_LIST);
        }
        "TB_ADDSTRING" => {
            unicode::write_wide(memory, 0x2_5000, &[0x53, 0x74, 0x72, 0, 0], false);
            send(memory, 0x44D, 0, 0x2_5000);
        }
        "TB_HIDEBUTTON 2 on and off" => {
            send(memory, 0x404, 2, 1);
            send(memory, 0x404, 2, 0);
        }
        "TB_SETSTATE 1 TBSTATE_ENABLED TBSTATE_CHECKED" => drop(send(memory, 0x411, 1, (TBSTATE_ENABLED | TBSTATE_CHECKED) as u32)),
        "SetWindowPos 500 x 70" => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                (window.width, window.height) = (500, 70);
            }
            send(memory, 0x0005, 0, 500 | 70 << 16);
        }
        "TB_CHANGEBITMAP 1 2" => drop(send(memory, 0x42B, 1, 2)),
        "TB_SETINDENT 5" => drop(send(memory, 0x42F, 5, 0)),
        "TB_SETIMAGELIST 24 x 24" => drop(send(memory, 0x430, 0, f.big)),
        "TB_SETIMAGELIST 0" => drop(send(memory, 0x430, 0, 0)),
        "TB_SETDRAWTEXTFLAGS DT_RIGHT" => drop(send(memory, 0x446, 2, 2)),
        "TB_AUTOSIZE" => drop(send(memory, 0x421, 0, 0)),
        other => panic!("{other}"),
    }
}

/// #1086: what a toolbar's BTNS_AUTOSIZE buttons keep and what measures
/// them again, version 6's labels after WM_SETFONT, and the standard
/// images, small and large, replayed from Windows Server 2025, comctl32
/// versions 5 and 6 (`scripts/windows-oracle/tb1086.c`, run 50801590477,
/// kept as `testdata/tb1086-windows.txt` and `tb1086v6-windows.txt`;
/// Server 2022 the same). The labels are in DejaVu Sans 16 and 24 there
/// and here, so every number is Windows' own: at each step
/// TB_GETBUTTONSIZE, and each button's rectangle and TBIF_SIZE width.
///
/// Where a toolbar starts in its own font (Segoe UI 9 there) its first
/// step is not compared; version 5 measures everything again at
/// WM_SETFONT, and version 6, which does not, is compared with itself:
/// WM_SETFONT changes nothing, as on Windows.
///
/// Left out (`UNLIKE`, #1184 and #1185): a button whose iString is a string's number
/// takes its label when TB_ADDSTRING adds the string later, and
/// TBSTYLE_EX_MIXEDBUTTONS hides no label without TBSTYLE_LIST.
#[test]
fn a_toolbars_autosize_buttons_keep_their_widths_as_on_windows() {
    // (version 6 or both, what the case's name holds, why.)
    const UNLIKE: [(Option<bool>, &str, &str); 3] = [
        (None, "no labels, TB_ADDSTRING", "#1184: a button's iString names a string added later"),
        (None, "not TBSTYLE_LIST, labels, TB_SETEXTENDEDSTYLE TBSTYLE_EX_MIXEDBUTTONS", "#1185: TBSTYLE_EX_MIXEDBUTTONS without TBSTYLE_LIST"),
        (None, "then TB_SETEXTENDEDSTYLE TBSTYLE_EX_MIXEDBUTTONS", "#1185: TBSTYLE_EX_MIXEDBUTTONS without TBSTYLE_LIST"),
    ];
    let mut checked = 0;
    let mut wrong: Vec<String> = Vec::new();
    for (oracle, v6) in [(include_str!("../testdata/tb1086-windows.txt"), false), (include_str!("../testdata/tb1086v6-windows.txt"), true)] {
        // (section, case, steps)
        let mut cases: Vec<(&str, &str, Vec<&str>)> = Vec::new();
        let mut section = "";
        for line in oracle.lines().skip(1) {
            if let Some(step) = line.strip_prefix("    ") {
                cases.last_mut().unwrap().2.push(step);
            } else if let Some(name) = line.strip_prefix("  ") {
                cases.push((section, name, Vec::new()));
            } else {
                section = line;
            }
        }
        assert_eq!(cases.len(), 3 + 4 * 33 + 2 * 4 * 10 + 2 * (4 * 8 + 3 * 4) + 4, "v6 {v6}");
        for (section, name, steps) in &cases {
            let list = name.starts_with("TBSTYLE_LIST");
            let labels = name.contains(", labels") || *section == "1086 fonts";
            let (ctx, mut memory, hwnd) = labelled_toolbar(8, if list { TBSTYLE_LIST } else { 0 });
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
            let images = |size: i32| {
                let handle = new_image_list(&ctx, size, size);
                let blank = IconImage { width: size, height: size, pixels: vec![None; (size * size) as usize] };
                ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&handle).unwrap().push(vec![blank; 3]);
                handle
            };
            let f = Fonts { f16: font(&ctx, "DejaVu Sans", -16), f24: font(&ctx, "DejaVu Sans", -24), big: images(24), small: images(16) };
            if crate::win32::ttfont::handle_font(&ctx.shared.borrow(), f.f16).is_none_or(|font| font.face.win_family != "DejaVu Sans") {
                eprintln!("skipping: DejaVu Sans is not in the fonts folder");
                return;
            }
            let font_of = |name: &str| if name.ends_with("24") { f.f24 } else { f.f16 };
            if *section == "1086 labels" {
                // The labels are as wide here as there.
                let (what, rest) = name.split_once(": ").unwrap();
                if what == "its own font" {
                    continue;
                }
                let label = LabelFont::of(&ctx, font_of(what)).drawn();
                let mut parts = rest.split("; ");
                assert_eq!(format!("tmHeight {}", label.height()), parts.next().unwrap(), "{what}");
                for part in parts {
                    let (text, width) = part.rsplit_once(' ').unwrap();
                    assert_eq!(label.width(&ctx, &text.encode_utf16().collect::<Vec<u16>>()), width.parse::<i32>().unwrap(), "{what}: {text}");
                }
                continue;
            }
            if UNLIKE.iter().any(|(version, part, _)| version.is_none_or(|v| v == v6) && name.contains(part)) {
                continue;
            }
            let parts: Vec<&str> = name.split(", ").collect();
            let action = parts.last().unwrap().trim_start_matches("then ");
            let own_font = name.contains("its own font");
            let add_bitmap = |memory: &mut Memory, id: u32, count: u32| {
                for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, id), (0x2_600C, 0)] {
                    memory.write_u32(at, value).unwrap();
                }
                toolbar_proc(&ctx, memory, hwnd, 0x413, count, 0x2_6000)
            };
            match *section {
                "1086 stored" => {
                    toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, f.f16, 0);
                    toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, f.big);
                }
                "1086 fonts" => {
                    if !own_font {
                        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, font_of(parts[1]), 0);
                    }
                    add_bitmap(&mut memory, 0, 0);
                }
                _ => drop(toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, f.f16, 0)),
            }
            let mut before: Option<(Seen, Seen)> = None;
            let mut mine = 0;
            for step in steps {
                let what = format!("v6 {v6}, {name}, {step}");
                if let Some(rest) = step.strip_prefix("TB_ADDBITMAP ") {
                    // "ID -> first, its image list set W x H of COUNT"
                    let n = numbers(rest);
                    let first = add_bitmap(&mut memory, n[0] as u32, [15, 12, 5][n[0] as usize / 4]);
                    let handle = toolbar_proc(&ctx, &mut memory, hwnd, 0x431, 0, 0);
                    assert_eq!(handle == mine, rest.contains("the same"), "{what}");
                    let got = ctx.shared.borrow().ext.get::<ImageLists>().get(&handle).map(|l| (l.width, l.height, l.images.len() as i32)).unwrap();
                    assert_eq!((first as i32, got), (n[1], (n[2], n[3], n[4])), "{what}");
                    checked += 1;
                    continue;
                }
                let (when, rest) = step.split_once(": ").unwrap();
                match when {
                    "after the buttons" => four_buttons(&ctx, &mut memory, hwnd, labels),
                    "after TB_SETIMAGELIST 16 x 16" => drop(toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, f.small)),
                    "after TB_SETIMAGELIST" => {
                        mine = images(16);
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, mine);
                    }
                    "after it" => act(&ctx, &mut memory, hwnd, &f, action, labels),
                    "after TB_AUTOSIZE" => act(&ctx, &mut memory, hwnd, &f, "TB_AUTOSIZE", labels),
                    "after WM_SETFONT" => drop(toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, font_of(parts[2]), 0)),
                    "after TB_SETBITMAPSIZE" => {
                        let n = numbers(name.split_once("TB_SETBITMAPSIZE ").unwrap().1);
                        toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, n[0] as u32 | (n[1] as u32) << 16);
                    }
                    "after TB_ADDBITMAP" => {}
                    other => panic!("{what}: {other}"),
                }
                let (ours, want) = (seen(&ctx, &mut memory, hwnd), parse(rest));
                if own_font {
                    match (when, v6) {
                        ("after the buttons", _) => {
                            before = Some((ours, want));
                            continue;
                        }
                        ("after WM_SETFONT", true) => {
                            let (ours_before, want_before) = before.as_ref().unwrap();
                            assert_eq!(&want, want_before, "{what}: Windows' stay");
                            assert_eq!(&ours, ours_before, "{what}: ours stay");
                            checked += 1;
                            continue;
                        }
                        (_, true) => continue,
                        _ => {}
                    }
                }
                if ours != want {
                    let short = |s: &Seen| format!("{}x{} {:?}", s.0 .0, s.0 .1, s.1.iter().map(|(r, cx)| (r.width(), r.height(), r.top, *cx)).collect::<Vec<_>>());
                    wrong.push(format!("{what}\n  ours {}\n  want {}", short(&ours), short(&want)));
                }
                checked += 1;
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} steps:\n{}", wrong.len(), wrong.iter().take(40).map(|w| w.chars().take(420).collect::<String>()).collect::<Vec<_>>().join("\n"));
    assert!(checked >= 2300, "{checked}");
}
