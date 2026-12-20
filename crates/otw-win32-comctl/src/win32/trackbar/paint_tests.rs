//! Tests of what the trackbar draws and asks its parent while drawing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{ORACLE_1004, ORACLE_1004_V6, ORACLE_982, ORACLE_982_V6, ORACLE_V6, PARENT, Parent, after, at, hex, number, program, rect_of, section, section_of, send, track, track_at, track_in};

/// A paint of the whole control, its NM_CUSTOMDRAW written down.
fn painted_all(ctx: &ApiContext, m: &mut Parent, hwnd: u32) -> Vec<String> {
    invalidate(ctx, hwnd);
    m.draws = true;
    user::update_window(ctx, m, hwnd);
    m.draws = false;
    m.take()
}

/// #982: NM_CUSTOMDRAW, replayed from `track982.c`'s "custom draw"
/// section. Windows draws from a bitmap of its own and asks about the
/// items it draws anew only: after each change the probe made, a paint
/// of the whole control announces none ("nothing", "TBM_SETPAGESIZE
/// 4", a move it drew at once: "TBM_SETPOS 1 3", the keys, the thumb
/// dragged), the channel and the thumb (version 5 "disabled",
/// "enabled"), or the ticks too (a range or selection set without a
/// redraw, "TBM_SETTIC 7", the focus, "resized", a new style,
/// WM_SYSCOLORCHANGE, WM_SETTINGCHANGE; version 6 also WM_ENABLE,
/// WM_THEMECHANGED and the thumb pressed, said CDIS_SELECTED);
/// CDDS_POSTPAINT has the thumb's item when it was drawn anew, else
/// item 0.
#[test]
fn the_parent_is_asked_about_the_parts_drawn_anew() {
    for (oracle, themed) in [(ORACLE_982, false), (ORACLE_982_V6, true)] {
        let lines = section_of(oracle, "custom draw");
        let mut blocks = 0;
        let mut i = 0;
        while i < lines.len() {
            let Some(head) = lines[i].strip_prefix("  custom draw of a trackbar style ") else {
                i += 1;
                continue;
            };
            let style = hex(head.split_whitespace().next().unwrap().trim_end_matches(','));
            let answer = hex(after(head, "answered")[0]);
            blocks += 1;
            i += 1;
            let (ctx, mut m) = program(themed);
            m.draw = answer;
            let hwnd = track_at(&ctx, &mut m, 0, style, (10, 10), (150, 30));
            let mut released = 0;
            while i < lines.len() && lines[i].starts_with("   ") {
                let label = lines[i].trim();
                let (what, _) = label.rsplit_once(':').unwrap();
                i += 1;
                let expected: Vec<String> = lines[i..].iter().take_while(|l| l.starts_with("    NM_CUSTOMDRAW")).map(|l| l.trim().to_string()).collect();
                i += expected.len();
                if what.starts_with("WM_PRINTCLIENT") || what.starts_with("WM_PAINT with") {
                    // (Not replayed: OTW draws these as a WM_PAINT.)
                    continue;
                }
                let thumb_middle = |m: &mut Parent| {
                    let r = rect_of(&ctx, m, hwnd, TBM_GETTHUMBRECT);
                    (r.left + r.right) / 2
                };
                let mut paint_answer = answer;
                let mut skip_thumb = false;
                match what {
                    "created (hidden), then shown" | "nothing" | "the next paint" => {}
                    "TBM_SETRANGE 1 0..10" | "TBM_SETRANGE 1 0..10 (the same)" => drop(send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16)),
                    "TBM_SETPOS 1 0 (the same)" => drop(send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 0)),
                    "TBM_SETPOS 1 3" => drop(send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 3)),
                    "TBM_SETPOS 0 5" => drop(send(&ctx, &mut m, hwnd, TBM_SETPOS, 0, 5)),
                    "TBM_SETRANGEMAX 0 20" => drop(send(&ctx, &mut m, hwnd, TBM_SETRANGEMAX, 0, 20)),
                    "TBM_SETTIC 7" => drop(send(&ctx, &mut m, hwnd, TBM_SETTIC, 0, 7)),
                    "TBM_SETTICFREQ 2" => drop(send(&ctx, &mut m, hwnd, TBM_SETTICFREQ, 2, 0)),
                    "TBM_CLEARTICS 1" => drop(send(&ctx, &mut m, hwnd, TBM_CLEARTICS, 1, 0)),
                    "TBM_SETSEL 1 2..6" => drop(send(&ctx, &mut m, hwnd, TBM_SETSEL, 1, 2 | 6 << 16)),
                    "TBM_SETSELEND 0 8" => drop(send(&ctx, &mut m, hwnd, TBM_SETSELEND, 0, 8)),
                    "TBM_SETPAGESIZE 4" => drop(send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 4)),
                    "TBM_SETLINESIZE 2" => drop(send(&ctx, &mut m, hwnd, TBM_SETLINESIZE, 0, 2)),
                    "TBM_SETTHUMBLENGTH 15" => drop(send(&ctx, &mut m, hwnd, TBM_SETTHUMBLENGTH, 15, 0)),
                    "TBM_SETTIPSIDE" => drop(send(&ctx, &mut m, hwnd, TBM_SETTIPSIDE, TBTS_BOTTOM, 0)),
                    "disabled" => drop(user::enable_window(&ctx, &mut m, hwnd, false)),
                    "enabled" => drop(user::enable_window(&ctx, &mut m, hwnd, true)),
                    "the focus taken" => drop(user::set_focus(&ctx, &mut m, hwnd)),
                    "WM_UPDATEUISTATE UIS_CLEAR UISF_HIDEFOCUS" => drop(send(&ctx, &mut m, hwnd, 0x0128, 2 | 1 << 16, 0)),
                    "the Right key" => {
                        send(&ctx, &mut m, hwnd, 0x0100, 0x27, 0);
                        send(&ctx, &mut m, hwnd, 0x0101, 0x27, 0);
                    }
                    "End, then Right at the end" => {
                        for vk in [0x23, 0x27] {
                            send(&ctx, &mut m, hwnd, 0x0100, vk, 0);
                            send(&ctx, &mut m, hwnd, 0x0101, vk, 0);
                        }
                    }
                    "the focus lost" | "the focus given back" => drop(user::set_focus(&ctx, &mut m, PARENT)),
                    "TBM_SETPOS 1 5, the thumb pressed" => {
                        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
                        let x = thumb_middle(&mut m);
                        send(&ctx, &mut m, hwnd, 0x0201, 1, at(x, 12));
                    }
                    "moved 20 along" => {
                        let x = thumb_middle(&mut m);
                        send(&ctx, &mut m, hwnd, 0x0200, 1, at(x + 20, 12));
                    }
                    "released" if released == 0 => {
                        released += 1;
                        let x = thumb_middle(&mut m);
                        send(&ctx, &mut m, hwnd, 0x0202, 0, at(x, 12));
                    }
                    "the channel pressed" => {
                        user::set_focus(&ctx, &mut m, PARENT);
                        send(&ctx, &mut m, hwnd, 0x0201, 1, at(140, 12));
                    }
                    "released" => drop(send(&ctx, &mut m, hwnd, 0x0202, 0, at(140, 12))),
                    // SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED.
                    "SetWindowPos the same size, SWP_FRAMECHANGED" => drop(user::set_window_pos(&ctx, &mut m, hwnd, 0, 0, 0, 150, 30, 0x2 | 0x4 | 0x20)),
                    "moved" => drop(user::set_window_pos(&ctx, &mut m, hwnd, 0, 20, 20, 0, 0, 0x1 | 0x4)),
                    "resized" => drop(user::set_window_pos(&ctx, &mut m, hwnd, 0, 0, 0, 160, 30, 0x2 | 0x4)),
                    "SetWindowLong TBS_TOP" => {
                        let style = user::full_style(&ctx.shared.borrow().gui.window(hwnd).cloned().unwrap());
                        user::set_style(&ctx, &mut m, hwnd, -16, style | TBS_TOP);
                    }
                    "WM_SYSCOLORCHANGE" => drop(send(&ctx, &mut m, hwnd, 0x0015, 0, 0)),
                    "WM_SETTINGCHANGE" => drop(send(&ctx, &mut m, hwnd, 0x001A, 0, 0)),
                    "WM_THEMECHANGED" => drop(send(&ctx, &mut m, hwnd, 0x031A, 0, 0)),
                    "WM_SETFONT" => drop(send(&ctx, &mut m, hwnd, 0x0030, 0, 0)),
                    "a part invalidated (0 0 10 10)" => {}
                    "TBM_SETPOS 1 2, the paint answered CDRF_SKIPDEFAULT" => {
                        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 2);
                        paint_answer = CDRF_SKIPDEFAULT;
                    }
                    "TBM_SETPOS 1 3, the paint answered 0" => {
                        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 3);
                        paint_answer = 0;
                    }
                    "TBM_SETPOS 1 4, the thumb's item answered CDRF_SKIPDEFAULT" => {
                        skip_thumb = true;
                        m.skip = vec![TBCD_THUMB];
                        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 4);
                    }
                    other => panic!("a step {other}"),
                }
                m.take();
                m.draw = paint_answer;
                let got = painted_all(&ctx, &mut m, hwnd);
                m.draw = answer;
                if skip_thumb {
                    m.skip.clear();
                }
                assert_eq!(got, expected, "themed {themed}, style {style:x}, answered {answer:x}: {what}");
            }
        }
        assert_eq!(blocks, 2);
    }
}

/// #916: where the ticks and the selection are drawn, against the
/// probe's pictures of Windows' (a `k` is a tick's pixel, an `H` the
/// selection's): ticks 3 long a pixel from the thumb's end (the two
/// at the range's ends 4), below it, above with TBS_TOP, both sides
/// with TBS_BOTH, right and left of a vertical one; one tick a
/// position (TBS_AUTOTICKS); the selection's two triangles and its
/// bar between its ticks.
#[test]
fn ticks_and_the_selection_are_drawn_where_windows_draws_them() {
    let lines = section("pictures");
    let mut pictures = 0;
    for (index, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix("  picture style ") else { continue };
        let kind = number(after(rest, "kind")[0]);
        // The focus rectangle's dots are another colour; a picture
        // with it says nothing new of the ticks.
        if kind != 0 && kind != 4 {
            continue;
        }
        let style = hex(rest.split_whitespace().next().unwrap());
        let ex_style = hex(after(rest, "ex")[0]);
        // (A WS_EX_LAYOUTRTL control's picture, read through its
        // mirrored DC, is the plain one: Windows draws it in its
        // client area's own terms and the DC turns it round, as OTW
        // does, #982.)
        let size = after(rest, "size");
        let (w, h) = (number(size[0]), number(size[1]));
        let (min, max) = after(rest, "range")[0].split_once("..").map(|(a, b)| (number(a), number(b))).unwrap();
        let (ctx, mut m, hwnd) = track(ex_style, style, (w, h));
        send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, (min as u32) | (max as u32) << 16);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, number(after(rest, "pos")[0]) as u32);
        if style & TBS_ENABLESELRANGE != 0 {
            send(&ctx, &mut m, hwnd, TBM_SETSEL, 1, 3 | 7 << 16);
        }
        if kind == 4 {
            send(&ctx, &mut m, hwnd, TBM_SETTHUMBLENGTH, 30, 0);
        }
        let pic = with_trackbar(&ctx, hwnd, |t| picture(t, (w, h)));
        let rows: Vec<&str> = lines[index + 1..].iter().take_while(|l| l.starts_with("   |")).map(|l| l.trim().trim_matches('|')).collect();
        assert_eq!((rows.len() as i32, rows[0].len() as i32), (h, w), "{rest}");
        let cells = |letter: u8| -> std::collections::BTreeSet<(i32, i32)> {
            rows.iter().enumerate().flat_map(|(y, row)| row.bytes().enumerate().filter(move |&(_, b)| b == letter).map(move |(x, _)| (x as i32, y as i32))).collect()
        };
        // What is inside the window: a low control cuts the end ticks.
        let of = |rects: &[Rect]| -> std::collections::BTreeSet<(i32, i32)> { rects.iter().flat_map(|r| (r.top..r.bottom).flat_map(move |y| (r.left..r.right).map(move |x| (x, y)))).filter(|&(x, y)| x >= 0 && y >= 0 && x < w && y < h).collect() };
        assert_eq!(of(&[pic.ticks.clone(), pic.marks.clone()].concat()), cells(b'k'), "the ticks of {rest}");
        assert_eq!(of(&pic.selection.into_iter().collect::<Vec<_>>()), cells(b'H'), "the selection of {rest}");
        pictures += 1;
    }
    assert_eq!(pictures, 10);
    // Painting draws inside the window and nowhere else.
    let (ctx, mut m, hwnd) = track(0, TBS_AUTOTICKS | TBS_ENABLESELRANGE, (150, 30));
    send(&ctx, &mut m, hwnd, 0x000F, 0, 0);
}

/// What drew each pixel of Windows' picture `rows` (letters as the
/// probes print them, `legend` the "X is bbggrr" lines): '.' the
/// background, 't' a tick (c4c4c4), 'r' the channel's ring (d6d6d6),
/// 'c' its inside (eaeae7), 'H' the selection, 'k' its triangles, 'f'
/// a focus dot (0f0f0f), 'T' the thumb (the commonest other colour),
/// 'e' the edge of its point (any other).
fn windows_roles(rows: &[&str], legend: &[&str]) -> Vec<Vec<char>> {
    let colour_of = |letter: char| legend.iter().find_map(|l| l.trim().strip_prefix(&format!("{letter} is "))).map(|c| hex(c.trim()));
    let known = |letter: char| match letter {
        '.' | 'H' | 'k' => Some(letter),
        _ => match colour_of(letter) {
            Some(0xC4C4C4) => Some('t'),
            Some(0xD6D6D6) => Some('r'),
            Some(0xEAEAE7) => Some('c'),
            Some(0x0F0F0F) => Some('f'),
            _ => None,
        },
    };
    let mut counts = std::collections::BTreeMap::new();
    for row in rows {
        for letter in row.chars().filter(|&l| known(l).is_none()) {
            *counts.entry(letter).or_insert(0) += 1;
        }
    }
    let thumb = counts.iter().max_by_key(|(_, n)| **n).map(|(l, _)| *l);
    rows.iter().map(|row| row.chars().map(|l| known(l).unwrap_or(if Some(l) == thumb { 'T' } else { 'e' })).collect()).collect()
}

/// The same of OTW's picture of the trackbar `hwnd` (in a themed
/// program), painted as it paints, read as its client area shows it
/// (a mirrored one turned back, as a mirrored DC reads it).
fn otw_roles(ctx: &ApiContext, m: &mut Parent, hwnd: u32, from: (i32, i32), size: (i32, i32)) -> Vec<Vec<char>> {
    invalidate(ctx, hwnd);
    user::update_window(ctx, m, hwnd);
    let t = with_trackbar(ctx, hwnd, |t| t.clone());
    let look = Look { themed: true, vertical: t.vertical(), ..Look::default() };
    let ticks = look.part(if t.vertical() { 10 } else { 9 }, 1).0;
    let (fill, ring) = look.part(if t.vertical() { 2 } else { 1 }, 1);
    let thumbs: Vec<Rgb> = (1..=5).flat_map(|state| (3..=8).map(move |part| (part, state))).map(|(part, state)| look.part(part, state).0).collect();
    let back = sys_color(15);
    let (w, h) = client_size(ctx, hwnd);
    let flipped = mirrored(ctx, hwnd);
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        (from.1..from.1 + size.1)
            .map(|y| {
                (from.0..from.0 + size.0)
                    .map(|x| {
                        let x = if flipped { w - 1 - x } else { x };
                        let c = p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF;
                        let _ = h;
                        match c {
                            _ if c == back => '.',
                            _ if c == ticks => 't',
                            _ if c == ring => 'r',
                            _ if c == fill => 'c',
                            _ if c == sys_color(13) => 'H',
                            _ if c == sys_color(18) => 'k',
                            _ if c == back ^ 0xFF_FFFF => 'f',
                            _ if thumbs.contains(&c) => 'T',
                            _ => 'e',
                        }
                    })
                    .collect()
            })
            .collect()
    })
    .unwrap()
}

fn show(roles: &[Vec<char>]) -> String {
    roles.iter().map(|r| r.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// #1004: version 6 draws the theme's parts where and in the shapes
/// Windows' theme draws them, every pixel of `trackbar916.c`'s
/// version 6 pictures (11 of them: ticks below, above, both sides, a
/// selection, the focus, vertical, both vertical with a selection, at
/// the range's end, mirrored, a fixed thumb 30 long) by what drew
/// it: the ticks, the channel's ring and inside, the selection and
/// its triangles, the thumb and the half-coloured pixels at the ends
/// of its point's lines, the focus's dots. The colours are OTW's
/// built-in style's, not Windows' theme's.
#[test]
fn version_6_draws_the_themes_parts_where_windows_does() {
    let lines = section_of(ORACLE_V6, "pictures");
    let mut pictures = 0;
    for (index, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix("  picture style ") else { continue };
        let kind = number(after(rest, "kind")[0]);
        let style = hex(rest.split_whitespace().next().unwrap());
        let ex_style = hex(after(rest, "ex")[0]);
        let size = after(rest, "size");
        let (w, h) = (number(size[0]), number(size[1]));
        let (min, max) = after(rest, "range")[0].split_once("..").map(|(a, b)| (number(a), number(b))).unwrap();
        let (ctx, mut m, hwnd) = track_in(true, ex_style, style, (w, h));
        send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, (min as u32) | (max as u32) << 16);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, number(after(rest, "pos")[0]) as u32);
        if style & TBS_ENABLESELRANGE != 0 {
            send(&ctx, &mut m, hwnd, TBM_SETSEL, 1, 3 | 7 << 16);
        }
        match kind {
            1 => drop(user::set_focus(&ctx, &mut m, hwnd)),
            4 => drop(send(&ctx, &mut m, hwnd, TBM_SETTHUMBLENGTH, 30, 0)),
            _ => {}
        }
        let rows: Vec<&str> = lines[index + 1..].iter().take_while(|l| l.starts_with("   |")).map(|l| l.trim().trim_matches('|')).collect();
        let legend: Vec<&str> = lines[index + 1 + rows.len()..].iter().take_while(|l| l.contains(" is ")).copied().collect();
        let windows = windows_roles(&rows, &legend);
        let otw = otw_roles(&ctx, &mut m, hwnd, (0, 0), (w, h));
        assert_eq!(show(&otw), show(&windows), "{rest}");
        pictures += 1;
    }
    assert_eq!(pictures, 11);
}

/// #1004: version 6's thumb in each state (`track1004.c`, "states":
/// ticks below, above, both sides, none, vertical right, left and
/// both; normal, hot, pressed, with the focus, disabled), its pixels
/// and two round it, by what drew them; and its colour by the state:
/// the focus draws it as normal, the pointer on it hot, a press
/// pressed, a disabled control disabled (TUS_* of TKP_THUMB*), each
/// another colour. The channel and the ticks are the same in every
/// state.
#[test]
fn version_6_draws_the_thumb_in_its_state() {
    let lines = section_of(ORACLE_1004_V6, "states");
    let mut seen = 0;
    let mut colours = std::collections::BTreeMap::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix("  state style ") else { continue };
        let style = hex(rest.split_whitespace().next().unwrap());
        let size = after(rest, "size");
        let (w, h) = (number(size[0]), number(size[1]));
        let kind = number(after(rest, "kind")[0]);
        let (ctx, mut m, hwnd) = track_in(true, 0, style, (w, h));
        send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 2);
        let thumb = rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT);
        let expected: Vec<i32> = after(rest, "thumb")[..4].iter().map(|n| number(n)).collect();
        assert_eq!(vec![thumb.left, thumb.top, thumb.right, thumb.bottom], expected, "{rest}");
        let middle = at((thumb.left + thumb.right) / 2, (thumb.top + thumb.bottom) / 2);
        match kind {
            1 => drop(send(&ctx, &mut m, hwnd, 0x0200, 0, middle)),
            2 => drop(send(&ctx, &mut m, hwnd, 0x0201, 1, middle)),
            3 => drop(user::set_focus(&ctx, &mut m, hwnd)),
            4 => drop(user::enable_window(&ctx, &mut m, hwnd, false)),
            _ => {}
        }
        let from: Vec<i32> = after(lines[index + 1], "from").iter().map(|n| number(n)).collect();
        let rows: Vec<&str> = lines[index + 2..].iter().take_while(|l| l.starts_with("   |")).map(|l| l.trim().trim_matches('|')).collect();
        let legend: Vec<&str> = lines[index + 2 + rows.len()..].iter().take_while(|l| l.contains(" is ")).copied().collect();
        let windows = windows_roles(&rows, &legend);
        let otw = otw_roles(&ctx, &mut m, hwnd, (from[0], from[1]), (rows[0].len() as i32, rows.len() as i32));
        assert_eq!(show(&otw), show(&windows), "{rest}");
        let (x, y) = ((thumb.left + thumb.right) / 2, (thumb.top + thumb.bottom) / 2);
        let colour = {
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, hwnd, true, |p| p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF).unwrap()
        };
        colours.insert((style, kind), colour);
        seen += 1;
    }
    assert_eq!(seen, 35);
    for style in [1, 5, 9, 0x10, 3, 7, 0xB] {
        let of = |kind: i32| colours[&(style, kind)];
        assert_eq!(of(3), of(0), "style {style:x}: the focus draws it as normal");
        for kind in [1, 2, 4] {
            assert_ne!(of(kind), of(0), "style {style:x}, kind {kind}");
        }
    }
}

/// #1004: what the parent is sent while it paints (`track1004.c`,
/// "background", replayed in both versions): WM_CTLCOLORSTATIC (lParam
/// the control, its brush not used: the background stays
/// COLOR_BTNFACE), then NM_CUSTOMDRAW; in version 6 with
/// TBS_TRANSPARENTBKGND WM_ERASEBKGND and WM_PRINTCLIENT (PRF_CLIENT)
/// between them, the viewport moved by the control's place in the
/// parent (-10,-10), so the parent's picture shows behind the control
/// where it is in the parent: its blue up to x 110 of the parent's
/// client area, 100 of the control's, its yellow from there. Version
/// 5 has no TBS_TRANSPARENTBKGND.
#[test]
fn the_parent_is_asked_for_its_colour_and_its_background() {
    for (oracle, themed) in [(ORACLE_1004, false), (ORACLE_1004_V6, true)] {
        let lines = section_of(oracle, "background");
        let mut blocks = 0;
        let mut i = 0;
        while i < lines.len() {
            let Some(head) = lines[i].strip_prefix("  background style ") else {
                i += 1;
                continue;
            };
            blocks += 1;
            let style = hex(head.split(':').next().unwrap());
            let own = head.contains("own brush");
            i += 2;
            let expected: Vec<String> = lines[i..].iter().take_while(|l| l.starts_with("    ")).map(|l| l.trim().to_string()).collect();
            i += expected.len();
            let rows: Vec<&str> = lines[i..].iter().take_while(|l| l.starts_with("   |")).map(|l| l.trim().trim_matches('|')).collect();
            let legend: Vec<&str> = lines[i + rows.len()..].iter().take_while(|l| l.contains(" is ")).copied().collect();
            let (ctx, mut m) = program(themed);
            m.own_background = own;
            let hwnd = track_at(&ctx, &mut m, 0, style, (10, 10), (150, 30));
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 2);
            invalidate(&ctx, hwnd);
            m.messages = true;
            user::update_window(&ctx, &mut m, hwnd);
            m.messages = false;
            assert_eq!(m.take(), expected, "themed {themed}: {head}");
            // The background where Windows' first row has it.
            let colour_of = |letter: char| match letter {
                '.' => sys_color(15),
                _ => {
                    let c = hex(legend.iter().find_map(|l| l.trim().strip_prefix(&format!("{letter} is "))).unwrap().trim());
                    (c & 0xFF) << 16 | (c & 0xFF00) | c >> 16
                }
            };
            let mut shared = ctx.shared.borrow_mut();
            let row: Vec<Rgb> = user::with_painter(&mut shared, hwnd, true, |p| (0..rows[0].len() as i32).map(|x| p.surface.get(p.ox + x, p.oy).unwrap() & 0xFF_FFFF).collect()).unwrap();
            let want: Vec<Rgb> = rows[0].chars().map(colour_of).collect();
            assert_eq!(row, want, "themed {themed}: {head}");
        }
        assert_eq!(blocks, 5);
    }
}

/// #1004: WM_PRINTCLIENT and WM_PAINT with a DC (`track1004.c`,
/// "print"): the control draws the same picture into the DC given
/// (a memory DC; "pixels differing from the screen's: 0"), the parent
/// asked as for a paint; WM_PAINT with a DC leaves the window as
/// invalid as it was ("after it: invalid 0 0 150 30").
#[test]
fn a_dc_given_gets_the_same_picture() {
    for (oracle, themed) in [(ORACLE_1004, false), (ORACLE_1004_V6, true)] {
        let lines = section_of(oracle, "print");
        let mut blocks = 0;
        let mut i = 0;
        while i < lines.len() {
            let Some(head) = lines[i].strip_prefix("  print style ") else {
                i += 1;
                continue;
            };
            blocks += 1;
            i += 1;
            let style = hex(head.split(':').next().unwrap());
            let (ctx, mut m) = program(themed);
            m.own_background = head.contains("own background");
            let hwnd = track_at(&ctx, &mut m, 0, style, (10, 10), (150, 30));
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 2);
            invalidate(&ctx, hwnd);
            user::update_window(&ctx, &mut m, hwnd);
            let screen: Vec<Rgb> = {
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| (0..30).flat_map(|y| (0..150).map(move |x| (x, y))).map(|(x, y)| p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF).collect()).unwrap()
            };
            let gdi = |m: &mut Parent, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, "GDI32.dll", &crate::win32::ImportName::ByName(name.into()), args, 0).unwrap().value;
            let dc = gdi(&mut m, "CreateCompatibleDC", &[0]);
            let bitmap = gdi(&mut m, "CreateBitmap", &[150, 30, 1, 32, 0]);
            gdi(&mut m, "SelectObject", &[dc, bitmap]);
            for (step, msg) in [("WM_PRINTCLIENT PRF_CLIENT", WM_PRINTCLIENT), ("WM_PAINT with the DC, the control invalidated first", 0x000F)] {
                assert_eq!(lines[i].trim(), format!("{step}:"));
                i += 1;
                let expected: Vec<String> = lines[i..].iter().take_while(|l| l.starts_with("    ")).map(|l| l.trim().to_string()).collect();
                i += expected.len();
                gdi(&mut m, "PatBlt", &[dc, 0, 0, 150, 30, 0x00FF_0062]);
                if msg == 0x000F {
                    invalidate(&ctx, hwnd);
                }
                m.messages = true;
                let answer = send(&ctx, &mut m, hwnd, msg, dc, 4);
                m.messages = false;
                let mut got = m.take();
                got.push(format!("answered {answer}"));
                assert_eq!(got, expected, "themed {themed}, {head}: {step}");
                if msg == 0x000F {
                    assert_eq!(lines[i].trim(), "after it: invalid 0 0 150 30");
                    i += 1;
                    let shared = ctx.shared.borrow();
                    assert!(!shared.gui.window(hwnd).unwrap().update.is_empty(), "still invalid");
                }
                assert_eq!(lines[i].trim(), "pixels differing from the screen's: 0");
                i += 1;
                let shared = ctx.shared.borrow();
                let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
                let drawn: Vec<Rgb> = (0..30).flat_map(|y| (0..150).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap() & 0xFF_FFFF).collect();
                assert!(drawn == screen, "themed {themed}, {head}: {step}: {} pixels differ", drawn.iter().zip(&screen).filter(|(a, b)| a != b).count());
            }
        }
        assert_eq!(blocks, 2);
    }
}

/// #1004: version 6's thumb is hot while the pointer is on it, and no
/// longer when it leaves (WM_MOUSELEAVE, watched for); not when the
/// control is disabled, and never in version 5.
#[test]
fn the_thumb_is_hot_under_the_pointer() {
    for themed in [false, true] {
        let (ctx, mut m, hwnd) = track_in(themed, 0, TBS_AUTOTICKS, (150, 30));
        let thumb = rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT);
        let on = at((thumb.left + thumb.right) / 2, 10);
        send(&ctx, &mut m, hwnd, 0x0200, 0, on);
        assert_eq!(with_trackbar(&ctx, hwnd, |t| t.hot), themed);
        if themed {
            assert_eq!(ctx.shared.borrow().gui.mouse_leave, hwnd, "watched");
        }
        send(&ctx, &mut m, hwnd, 0x0200, 0, at(140, 10));
        assert!(!with_trackbar(&ctx, hwnd, |t| t.hot), "off the thumb");
        send(&ctx, &mut m, hwnd, 0x0200, 0, on);
        send(&ctx, &mut m, hwnd, user::WM_MOUSELEAVE, 0, 0);
        assert!(!with_trackbar(&ctx, hwnd, |t| t.hot), "left");
        user::enable_window(&ctx, &mut m, hwnd, false);
        send(&ctx, &mut m, hwnd, 0x0200, 0, on);
        assert!(!with_trackbar(&ctx, hwnd, |t| t.hot), "disabled");
    }
}

/// #1004: the focus's dotted rectangle is DrawFocusRect's: the edge's
/// pixels whose x + y is odd inverted (0f0f0f on f0f0f0, both
/// versions, `track1004.c`'s "the focus" pictures: "A.A.A" along the
/// top from x 1).
#[test]
fn the_focus_is_drawn_as_drawfocusrect_draws_it() {
    for (oracle, themed) in [(ORACLE_1004, false), (ORACLE_1004_V6, true)] {
        assert!(oracle.contains("  state style 1 size 150 30 kind 3: ticks below, the focus; thumb 33 2 44 "));
        let (ctx, mut m, hwnd) = track_in(themed, 0, TBS_AUTOTICKS, (150, 30));
        user::set_focus(&ctx, &mut m, hwnd);
        invalidate(&ctx, hwnd);
        user::update_window(&ctx, &mut m, hwnd);
        let back = sys_color(15);
        let mut shared = ctx.shared.borrow_mut();
        let edge: Vec<(i32, i32, Rgb)> = user::with_painter(&mut shared, hwnd, true, |p| {
            let mut v = Vec::new();
            for x in 0..150 {
                for y in [0, 29] {
                    v.push((x, y, p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF));
                }
            }
            for y in 1..29 {
                for x in [0, 149] {
                    v.push((x, y, p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF));
                }
            }
            v
        })
        .unwrap();
        for (x, y, c) in edge {
            assert_eq!(c, if (x + y) & 1 == 1 { back ^ 0xFF_FFFF } else { back }, "themed {themed} at {x}, {y}");
        }
    }
}
