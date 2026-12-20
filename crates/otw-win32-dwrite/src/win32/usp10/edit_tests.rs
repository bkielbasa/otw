//! An edit control's and DrawText's lines beside Windows' (#884, #964, #965): edit884's and text964's lines replayed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::gdi_support::*;
use crate::win32::nt6::testing::Sparse;

/// One edit of scripts/windows-oracle/edit884.c's output: its kind, the
/// font's height, the text, and each line of numbers by its name.
struct Edit884 {
    kind: String,
    height: i32,
    text: Vec<u16>,
    rect: Vec<i32>,
    lines: Vec<(String, String)>,
}

impl Edit884 {
    fn numbers(&self, name: &str) -> Vec<i32> {
        let line = self.lines.iter().find(|line| line.0 == name).unwrap_or_else(|| panic!("no {name} line"));
        line.1.split_whitespace().map_while(|n| n.parse().ok()).collect()
    }
}

fn edit884() -> Vec<Edit884> {
    let mut edits: Vec<Edit884> = Vec::new();
    for line in include_str!("testdata/edit884-windows.txt").lines() {
        let Some((name, rest)) = line.split_once(' ') else { continue };
        if name == "edit" {
            let mut parts = rest.splitn(3, ' ');
            let (kind, height, rest) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
            let (text, rest) = rest[1..].split_once("\" client ").unwrap();
            let mut units = Vec::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    assert_eq!(chars.next(), Some('u'));
                    units.push(u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).unwrap());
                } else {
                    units.push(c as u16);
                }
            }
            let rect = rest.split_once("rect ").unwrap().1.split_once(' ').unwrap().0.split(',').map(|n| n.parse().unwrap()).collect();
            edits.push(Edit884 { kind: kind.into(), height: height.parse().unwrap(), text: units, rect, lines: Vec::new() });
        } else if let Some(edit) = edits.last_mut().filter(|_| name != "font") {
            edit.lines.push((name.into(), rest.into()));
        }
    }
    edits
}

/// An edit control's characters are where Uniscribe puts them (#884):
/// EM_POSFROMCHAR, EM_CHARFROMPOS, the caret and the selection's
/// background of the edits scripts/windows-oracle/edit884.c made on
/// Windows Server 2025 and 2022 (run 50471923468): single-line with and
/// without a border, centred, right-aligned, multiline, and 90 wide, in
/// DejaVu Sans at 16, 11 and 24 pixels, with kerned text ("AVATAR To
/// office"), ligatures ("fi ffl"), a combining mark and text that kerns
/// nowhere. The edit's own `ssa` line is ScriptStringCPtoX's of the same
/// text: its places are those from the formatting rectangle's left.
#[test]
fn an_edits_text_is_placed_as_uniscribe_places_it() {
    use crate::win32::user as core_user;
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let edits = edit884();
    assert_eq!(edits.len(), 55);
    let (_, mut memory) = crate::win32::nt6::testing::x86();
    // (The Edit class's procedure has an address here.)
    let ctx = ApiContext {
        builtin: std::rc::Rc::new([("OTW_EditProc".to_string(), 0x7000_0100)].into_iter().collect()),
        procs: std::rc::Rc::new([(0x7000_0100, "OTW_EditProc".to_string())].into_iter().collect()),
        ..ApiContext::default()
    };
    let top = 0x100;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: top, width: 700, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = top;
    core_user::ensure_surface(&mut ctx.shared.borrow_mut(), top);
    let (mut checked, mut wrong) = (0, Vec::new());
    for edit in &edits {
        let what = format!("{} {} {:?}", edit.kind, edit.height, String::from_utf16_lossy(&edit.text));
        let mut logfont = vec![0u8; 60];
        logfont[..4].copy_from_slice(&edit.height.to_le_bytes());
        logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
        logfont[28..39].copy_from_slice(b"DejaVu Sans");
        let _ = memory.write_bytes(0x200, &logfont);
        let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
        // (WS_CHILD | WS_VISIBLE | ES_NOHIDESEL, and the kind's styles.)
        let (style, width, height) = match edit.kind.as_str() {
            "single" => (0x80 | 0x0080_0000, 300, 26),
            "plain" => (0x80, 300, 22),
            "center" => (0x80 | 0x1 | 0x0080_0000, 300, 26),
            "right" => (0x80 | 0x2 | 0x0080_0000, 300, 26),
            "multi" => (0x4 | 0x0080_0000, 300, 60),
            "multicenter" => (0x4 | 0x1 | 0x0080_0000, 300, 60),
            "narrow" => (0x80 | 0x0080_0000, 90, 26),
            other => panic!("{other}"),
        };
        let params = core_user::CreateParams { class: "Edit".into(), style: 0x5000_0100 | style, parent: top, x: 10, y: 10, width, height, wide: true, title_wide: Some(edit.text.clone()), ..Default::default() };
        let hwnd = core_user::create_window(&ctx, &mut memory, params);
        assert_ne!(hwnd, 0);
        let mut send = |msg: u32, wparam: u32, lparam: u32| core_user::send(&ctx, &mut memory, hwnd, msg, wparam, lparam);
        send(0x30, font, 1); // WM_SETFONT
        send(0xB2, 0, 0x900); // EM_GETRECT
        let n = edit.text.len();
        // EM_POSFROMCHAR: each character's place; the end has none.
        let pos: Vec<i32> = (0..=n).map(|i| send(0xD6, i as u32, 0)).map(|at| if at == u32::MAX { -9999 } else { at as u16 as i16 as i32 }).collect();
        if pos != edit.numbers("pos") {
            wrong.push(format!("{what}: EM_POSFROMCHAR {pos:?}, Windows {:?}", edit.numbers("pos")));
        }
        let y = (send(0xD6, 0, 0) >> 16) as u16 as i16 as i32;
        assert_eq!(y, edit.numbers("posy")[0], "{what}: its y");
        // EM_CHARFROMPOS along the line: where the answer changes.
        let mut hits: Vec<String> = Vec::new();
        let mut last = u32::MAX;
        let row = edit.rect[1] + 2;
        for x in 0..width {
            let at = send(0xD7, 0, (x as u32 & 0xFFFF) | (row as u32) << 16) & 0xFFFF;
            if at != last {
                hits.push(format!("{x}:{at}"));
                last = at;
            }
        }
        let wanted = edit.lines.iter().find(|line| line.0 == "hit").unwrap().1.clone();
        if hits.join(" ") != wanted {
            wrong.push(format!("{what}: EM_CHARFROMPOS {}, Windows {wanted}", hits.join(" ")));
        }
        drop(send);
        // The caret with the selection at each place (the 90 wide edit
        // scrolls its text sideways on the way: #965).
        core_user::set_focus(&ctx, &mut memory, hwnd);
        {
            let carets: Vec<i32> = (0..=n)
                .map(|i| {
                    core_user::send(&ctx, &mut memory, hwnd, 0xB1, i as u32, i as u32); // EM_SETSEL
                    let caret = ctx.shared.borrow().gui.caret;
                    assert_eq!((caret.0, caret.2), (hwnd, edit.rect[1].max(edit.numbers("carety")[0])), "{what}: the caret's y at {i}");
                    caret.1
                })
                .collect();
            if carets != edit.numbers("caret") {
                wrong.push(format!("{what}: the caret {carets:?}, Windows {:?}", edit.numbers("caret")));
            }
        }
        // The selection's background: its first and last column (after
        // the probe's EM_SETSEL(0, 0) for the ink, which scrolls back).
        core_user::send(&ctx, &mut memory, hwnd, 0xB1, 0, 0);
        for line in edit.lines.iter().filter(|line| line.0 == "sel") {
            let v: Vec<i32> = line.1.split_whitespace().map(|n| n.parse().unwrap()).collect();
            core_user::send(&ctx, &mut memory, hwnd, 0xB1, v[0] as u32, v[1] as u32);
            let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
            let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[width as u32, height as u32, 1, 32, 0]);
            gdi(&ctx, &mut memory, "SelectObject", &[dc, bitmap]);
            core_user::send(&ctx, &mut memory, hwnd, 0x0318, dc, 4); // WM_PRINTCLIENT, PRF_CLIENT
            let picture = ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap();
            let wanted = crate::win32::gdi::sys_color(13) & 0xFF_FFFF;
            let columns: Vec<i32> = (0..width).filter(|&x| (0..height).any(|y| picture.get(x, y).is_some_and(|pixel| pixel & 0xFF_FFFF == wanted))).collect();
            if (columns.first().copied(), columns.last().copied()) != (Some(v[2]), Some(v[3])) {
                wrong.push(format!("{what}: selection {} to {} at {:?}..{:?}, Windows {}..{}", v[0], v[1], columns.first(), columns.last(), v[2], v[3]));
            }
            gdi(&ctx, &mut memory, "DeleteDC", &[dc]);
            gdi(&ctx, &mut memory, "DeleteObject", &[bitmap]);
        }
        core_user::destroy_window(&ctx, &mut memory, hwnd);
        checked += 1;
    }
    assert_eq!(checked, 55);
    // (The line that ends "Ty." too: the edit's line has its neutrals
    // merged into the letters' item, the y kerned to the full stop, #964.)
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// One text of scripts/windows-oracle/text964.c's output and its lines
/// by name (`items plain`, `ssa g-merge`, `calc`, ...).
fn text964() -> Vec<(Vec<u16>, Vec<(String, String)>)> {
    let mut texts: Vec<(Vec<u16>, Vec<(String, String)>)> = Vec::new();
    for line in include_str!("testdata/text964-windows.txt").lines() {
        if line.starts_with("scroll ") {
            break;
        }
        if let Some(text) = line.strip_prefix("text \"").and_then(|t| t.strip_suffix('"')) {
            texts.push((unescaped(text), Vec::new()));
            continue;
        }
        let Some(text) = texts.last_mut() else { continue };
        let words: Vec<&str> = line.splitn(3, ' ').collect();
        match words[..] {
            ["items" | "ssa", name, rest] => text.1.push((format!("{} {name}", words[0]), rest.into())),
            [name, ..] => text.1.push((name.into(), line[name.len()..].trim_start().into())),
            _ => {}
        }
    }
    texts
}

/// A probe's printed text: \uXXXX for what is not plain ASCII.
fn unescaped(text: &str) -> Vec<u16> {
    let mut units = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            assert_eq!(chars.next(), Some('u'));
            units.push(u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).unwrap());
        } else {
            units.push(c as u16);
        }
    }
    units
}

/// DrawText's and an edit control's line is shaped as
/// ScriptStringAnalyse shapes it with SCRIPT_CONTROL's
/// fMergeNeutralItems (#964): without it a full stop after a Latin
/// letter is an item of its own and is not kerned to it, with it the
/// line is one item. Windows Server 2025 and 2022 (run 50497184524,
/// scripts/windows-oracle/text964.c, kept as
/// `testdata/text964-windows.txt`), DejaVu Sans at 16: ScriptItemize's
/// items with no SCRIPT_CONTROL and with fMergeNeutralItems,
/// ScriptStringCPtoX of SSA_GLYPHS with each, and DT_CALCRECT's width,
/// which is the merged line's on Windows for each of 33 texts ("Ty."
/// 19, where SSA_GLYPHS alone measures 21).
#[test]
fn drawtext_shapes_its_line_with_neutrals_merged() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let Some(hdc) = dc_with(&ctx, &mut memory, "DejaVu Sans", 16) else { return };
    let texts = text964();
    assert_eq!(texts.len(), 33);
    let mut wrong = Vec::new();
    for (units, lines) in &texts {
        let text = String::from_utf16_lossy(units);
        let line = |name: &str| lines.iter().find(|l| l.0 == name).unwrap_or_else(|| panic!("{text:?}: no {name}")).1.clone();
        // Where the items start (Windows' eScript numbers are its
        // build's, OTW's its own).
        for (name, controls) in [("items plain", None), ("items merge", Some((1u32 << 24, 0u16)))] {
            let items = guest_items(&ctx, &mut memory, &text, controls);
            let ours: Vec<String> = items.iter().map(|it| it.pos.to_string()).collect();
            let printed = line(name);
            let windows: Vec<&str> = printed.split(' ').map(|item| item.split(':').next().unwrap()).collect();
            if ours != windows {
                wrong.push(format!("{text:?} {name}: {}, Windows {}", ours.join(" "), line(name)));
            }
        }
        // ScriptStringAnalyse(SSA_GLYPHS): the trailing edge of the last
        // character, then each one's leading edge.
        let len = put(&mut memory, 0x1000, &text);
        let _ = memory.write_u32(0x1F00, 1 << 24);
        let _ = memory.write_u32(0x1F10, 0);
        for (name, control, state) in [("ssa g", 0, 0), ("ssa g-merge", 0x1F00, 0x1F10)] {
            assert_eq!(usp(&ctx, &mut memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 3 / 2 + 16, u32::MAX, SSA_GLYPHS, 1000, control, state, 0, 0, 0, 0x800]), S_OK);
            let ssa = memory.read_u32(0x800).unwrap();
            let mut ours = vec![string_cp_to_x(&ctx, &mut memory, ssa, len - 1, 1)];
            ours.extend((0..len).map(|i| string_cp_to_x(&ctx, &mut memory, ssa, i, 0)));
            usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]);
            let ours: Vec<String> = ours.iter().map(i32::to_string).collect();
            if ours.join(" ") != line(name) {
                wrong.push(format!("{text:?} {name}: {}, Windows {}", ours.join(" "), line(name)));
            }
        }
        // DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX: the width.
        let _ = memory.write_bytes(0x980, &[0; 16]);
        user(&ctx, &mut memory, "DrawTextW", &[hdc, 0x1000, len, 0x980, 0x400 | 0x20 | 0x800]);
        let width = memory.read_u32(0x988).unwrap() as i32;
        let windows: i32 = line("calc").split(' ').next().unwrap().parse().unwrap();
        if width != windows {
            wrong.push(format!("{text:?} DT_CALCRECT {width}, Windows {windows}"));
        }
    }
    // (A right single quotation mark is an item of its own, with the
    // flag and without: #983.)
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A single-line edit scrolls sideways as Windows' does (#965): Windows
/// Server 2025 and 2022 (run 50497184524, scripts/windows-oracle/
/// text964.c's `scroll` lines in `testdata/text964-windows.txt`), DejaVu
/// Sans at 16, edits 24 to 200 wide with a border and without, centred
/// and right-aligned, three texts longer than they are: with the
/// selection put at each place along the text with EM_SETSEL, forwards,
/// backwards and to the end and back, where the text starts
/// (EM_POSFROMCHAR of its first character) and where the caret is.
/// (13,832 places in five tests, which run side by side: in one they took
/// 16 s, #937.)
#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_bordered_1() {
    edit_scrolls_as_windows_does(&["single"], Some(0), 3000);
}

#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_bordered_2() {
    edit_scrolls_as_windows_does(&["single"], Some(1), 3000);
}

#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_plain_1() {
    edit_scrolls_as_windows_does(&["plain"], Some(0), 3000);
}

#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_plain_2() {
    edit_scrolls_as_windows_does(&["plain"], Some(1), 3000);
}

#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_aligned() {
    edit_scrolls_as_windows_does(&["right", "center"], None, 400);
}

/// The `scroll` blocks of `kinds` (every other one of each kind, from
/// the first or the second, with `half`): at least `at_least` places.
fn edit_scrolls_as_windows_does(kinds: &[&str], half: Option<usize>, at_least: usize) {
    use crate::win32::user as core_user;
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let (_, mut memory) = crate::win32::nt6::testing::x86();
    let ctx = ApiContext {
        builtin: std::rc::Rc::new([("OTW_EditProc".to_string(), 0x7000_0100)].into_iter().collect()),
        procs: std::rc::Rc::new([(0x7000_0100, "OTW_EditProc".to_string())].into_iter().collect()),
        ..ApiContext::default()
    };
    let top = 0x100;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: top, width: 700, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = top;
    core_user::ensure_surface(&mut ctx.shared.borrow_mut(), top);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-16i32).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..39].copy_from_slice(b"DejaVu Sans");
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
    let lines: Vec<&str> = include_str!("testdata/text964-windows.txt").lines().skip_while(|line| !line.starts_with("scroll ")).take_while(|line| !line.starts_with("wrap ")).collect();
    let (mut checked, mut wrong) = (0, Vec::new());
    let mut of_kind = 0;
    for block in lines.chunks(4) {
        let head = block[0];
        let mut words = head.splitn(4, ' ').skip(1);
        let (kind, width) = (words.next().unwrap(), words.next().unwrap().parse::<i32>().unwrap());
        if !kinds.contains(&kind) {
            continue;
        }
        of_kind += 1;
        if half.is_some_and(|half| of_kind % 2 != half) {
            continue;
        }
        let rest = words.next().unwrap();
        let (text, rect) = rest[1..].split_once("\" rect ").unwrap();
        let style = match kind {
            "single" => 0x80 | 0x0080_0000,
            "plain" => 0x80,
            "right" => 0x80 | 0x2 | 0x0080_0000,
            "center" => 0x80 | 0x1 | 0x0080_0000,
            other => panic!("{other}"),
        };
        let params = core_user::CreateParams { class: "Edit".into(), style: 0x5000_0100 | style, parent: top, x: 10, y: 10, width, height: 26, wide: true, title_wide: Some(w(text)), ..Default::default() };
        let hwnd = core_user::create_window(&ctx, &mut memory, params);
        core_user::send(&ctx, &mut memory, hwnd, 0x30, font, 1); // WM_SETFONT
        core_user::set_focus(&ctx, &mut memory, hwnd);
        core_user::send(&ctx, &mut memory, hwnd, 0xB2, 0, 0x900); // EM_GETRECT
        let ours_rect: Vec<String> = (0..4).map(|k| (memory.read_u32(0x900 + k * 4).unwrap() as i32).to_string()).collect();
        let what = format!("{kind} {width} {text:?}");
        if ours_rect.join(",") != rect {
            wrong.push(format!("{what}: rect {}, Windows {rect}", ours_rect.join(",")));
        }
        for line in &block[1..] {
            let (name, places) = line.split_once(' ').unwrap();
            for place in places.split(' ') {
                let (i, rest) = place.split_once(':').unwrap();
                let i: u32 = i.parse().unwrap();
                core_user::send(&ctx, &mut memory, hwnd, 0xB1, i, i); // EM_SETSEL
                let first = core_user::send(&ctx, &mut memory, hwnd, 0xD6, 0, 0) as u16 as i16 as i32; // EM_POSFROMCHAR
                let caret = ctx.shared.borrow().gui.caret.1;
                let ours = format!("{first},{caret}");
                if ours != rest {
                    wrong.push(format!("{what} {name} at {i}: {ours}, Windows {rest}"));
                }
                checked += 1;
            }
        }
        core_user::destroy_window(&ctx, &mut memory, hwnd);
    }
    assert!(checked > at_least, "{checked}");
    let configs: std::collections::BTreeSet<&str> = wrong.iter().map(|line| line.split('"').next().unwrap()).collect();
    assert!(wrong.is_empty(), "{} of {checked} in {configs:?}:\n{}", wrong.len(), wrong.iter().take(40).map(|line| line.as_str()).collect::<Vec<_>>().join("\n"));
}

/// A multiline edit wraps its kerned lines as Windows' does (#965):
/// Windows Server 2025 and 2022 (run 50497184524, text964.c's `wrap`
/// lines in `testdata/text964-windows.txt`), DejaVu Sans at 16, edits 40
/// to 319 wide with a border and five texts, kerned ("To To To", "AV AV",
/// "WAVE Toy fi ffl Ty.") and not: EM_GETRECT, EM_GETLINECOUNT and each
/// line's EM_LINEINDEX.
#[test]
fn a_multiline_edit_wraps_its_kerned_lines_as_windows_does() {
    use crate::win32::user as core_user;
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let (_, mut memory) = crate::win32::nt6::testing::x86();
    let ctx = ApiContext {
        builtin: std::rc::Rc::new([("OTW_EditProc".to_string(), 0x7000_0100)].into_iter().collect()),
        procs: std::rc::Rc::new([(0x7000_0100, "OTW_EditProc".to_string())].into_iter().collect()),
        ..ApiContext::default()
    };
    let top = 0x100;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: top, width: 700, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = top;
    core_user::ensure_surface(&mut ctx.shared.borrow_mut(), top);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-16i32).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..39].copy_from_slice(b"DejaVu Sans");
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
    let (mut checked, mut wrong) = (0, Vec::new());
    for line in include_str!("testdata/text964-windows.txt").lines().filter(|line| line.starts_with("wrap ")) {
        let (width, rest) = line[5..].split_once(' ').unwrap();
        let width: i32 = width.parse().unwrap();
        let (text, rest) = rest[1..].split_once("\" rect ").unwrap();
        let (rect, lines) = rest.split_once(" lines ").unwrap();
        let params = core_user::CreateParams { class: "Edit".into(), style: 0x5000_0000 | 0x4 | 0x0080_0000, parent: top, x: 10, y: 10, width, height: 200, wide: true, title_wide: Some(w(text)), ..Default::default() };
        let hwnd = core_user::create_window(&ctx, &mut memory, params);
        core_user::send(&ctx, &mut memory, hwnd, 0x30, font, 1); // WM_SETFONT
        core_user::send(&ctx, &mut memory, hwnd, 0xB2, 0, 0x900); // EM_GETRECT
        let ours_rect: Vec<String> = (0..4).map(|k| (memory.read_u32(0x900 + k * 4).unwrap() as i32).to_string()).collect();
        let count = core_user::send(&ctx, &mut memory, hwnd, 0xBA, 0, 0); // EM_GETLINECOUNT
        let mut ours = vec![count.to_string()];
        ours.extend((0..count).map(|k| core_user::send(&ctx, &mut memory, hwnd, 0xBB, k, 0).to_string())); // EM_LINEINDEX
        if ours_rect.join(",") != rect || ours.join(" ") != lines {
            wrong.push(format!("{width} {text:?}: rect {} lines {}, Windows {rect} lines {lines}", ours_rect.join(","), ours.join(" ")));
        }
        checked += 1;
        core_user::destroy_window(&ctx, &mut memory, hwnd);
    }
    assert_eq!(checked, 5 * 94);
    assert!(wrong.is_empty(), "{} of {checked}:\n{}", wrong.len(), wrong.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
}
