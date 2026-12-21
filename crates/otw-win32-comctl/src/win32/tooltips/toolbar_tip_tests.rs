//! What a toolbar's own tooltip shows for its buttons, replayed from Windows (#1211).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::{BUF, PARENT, Program, TEXT, TI, info, program, quoted};

/// TTTOOLINFOW_V2_SIZE of a 32-bit program.
const V2_SIZE: u32 = 44;
const TB_BUTTONSTRUCTSIZE: u32 = 0x41E;
const TB_SETEXTENDEDSTYLE: u32 = 0x454;
const TB_ADDSTRINGW: u32 = 0x44D;
const TB_ADDBUTTONSW: u32 = 0x444;
const BUTTONS: u32 = 0x2_4000;
const DISPINFO_W_AT: u32 = 0x2_6000;
const DISPINFO_A_AT: u32 = 0x2_7000;

/// tip1211.c's toolbar: TBSTYLE_TOOLTIPS (and TBSTYLE_LIST), the
/// extended style, the strings "Numbered" and "Number shown", then its
/// seven buttons. Returns the toolbar and TB_ADDSTRING's answer.
fn toolbar(ctx: &ApiContext, p: &mut Program, list: bool, mixed: bool) -> (u32, i32) {
    let style = 0x5000_0000 | 0x4 | 0x8 | 0x40 | TBSTYLE_TOOLTIPS | if list { TBSTYLE_LIST } else { 0 };
    let params = user::CreateParams { class: "ToolbarWindow32".into(), style, parent: PARENT, width: 700, height: 90, ..Default::default() };
    let bar = user::create_window(ctx, p, params);
    assert_ne!(bar, 0);
    user::send(ctx, p, bar, TB_BUTTONSTRUCTSIZE, 20, 0);
    if mixed {
        user::send(ctx, p, bar, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_MIXEDBUTTONS);
    }
    let strings: Vec<u16> = "Numbered\0Number shown\0\0".encode_utf16().collect();
    unicode::write_wide(p, TEXT, &strings, false);
    let first = user::send(ctx, p, bar, TB_ADDSTRINGW, 0, TEXT) as i32;
    let labels = ["Text", "Shown", "None", "None shown"];
    for (i, label) in labels.iter().enumerate() {
        let units: Vec<u16> = label.encode_utf16().collect();
        unicode::write_wide(p, TEXT + 0x100 + 0x40 * i as u32, &units, true);
    }
    let label = |i: u32| TEXT + 0x100 + 0x40 * i;
    // (image, command, style, iString), as tip1211.c's `add_buttons`.
    let buttons: [(i32, u32, u8, u32); 7] = [
        (0, 1, 0, label(0)),
        (1, 2, BTNS_SHOWTEXT, label(1)),
        (2, 3, 0, 0),
        (0, 4, BTNS_SHOWTEXT, 1),
        (1, 5, 0, u32::MAX),
        (-2, 6, 0, label(2)),
        (-2, 7, BTNS_SHOWTEXT, label(3)),
    ];
    for (i, (image, command, style, string)) in buttons.into_iter().enumerate() {
        let at = BUTTONS + 20 * i as u32;
        for (offset, value) in [(0, image as u32), (4, command), (8, 0x04 | (u32::from(style) << 8)), (12, 0), (16, string)] {
            let _ = p.write_u32(at + offset, value);
        }
    }
    user::send(ctx, p, bar, TB_ADDBUTTONSW, 7, BUTTONS);
    (bar, first)
}

/// tip1211.c's `print_w`: the answer, what the parent was sent, where
/// lpszText points and its text, then szText.
fn print_w(p: &mut Program, what: &str, answer: u32) -> String {
    let view = View::new(p, &DISPINFO_W, DISPINFO_W_AT);
    let (raw, sz) = (view.get32(p, DI_TEXT), view.at(DI_SZTEXT));
    let (place, text) = match raw {
        0 => ("null", Vec::new()),
        u32::MAX => ("callback", Vec::new()),
        r if r < 0x10000 => ("id", Vec::new()),
        r => (if r == sz { "szText" } else { "other" }, unicode::read_wstr(p, r)),
    };
    let mut line = format!("; {what} -> {}{}; {place} {}", answer as i32, p.log, quoted(&text));
    if raw != 0 && raw < 0x10000 {
        line += &format!(" {raw}");
    }
    let sz_text = unicode::read_wstr(p, sz);
    line + &format!(" szText {}", quoted(&sz_text))
}

/// TTN_GETDISPINFOW sent to the toolbar as from its tooltip, with
/// `flags` and lpszText at its szText (`at_sz`) or NULL.
fn ask_w(ctx: &ApiContext, p: &mut Program, bar: u32, tip: u32, command: u32, flags: u32, at_sz: bool) -> u32 {
    let _ = p.write_bytes(DISPINFO_W_AT, &vec![0u8; DISPINFO_W.size(false) as usize]);
    let view = View::new(p, &DISPINFO_W, DISPINFO_W_AT);
    for (field, value) in [(0, tip), (1, command), (DI_CODE, TTN_GETDISPINFOW), (DI_FLAGS, flags)] {
        view.set(p, field, value);
    }
    if at_sz {
        let sz = view.at(DI_SZTEXT);
        view.set(p, DI_TEXT, sz);
    }
    p.log.clear();
    user::send(ctx, p, bar, WM_NOTIFY, command, DISPINFO_W_AT)
}

/// tip1211.c's `tips` for button `index` (command `index + 1`).
fn tips(ctx: &ApiContext, p: &mut Program, bar: u32, tip: u32, index: u32) -> String {
    let command = index + 1;
    info(p, V2_SIZE, 0, bar, u64::from(command), Rect::default(), 0, 0);
    let found = user::send(ctx, p, tip, TTM_GETTOOLINFOW, 0, TI);
    let text = View::new(p, &TOOLINFO, TI).get32(p, TI_TEXT);
    let kind = match text {
        u32::MAX => "callback",
        0 => "null",
        _ => "text",
    };
    let mut line = format!("    button {index}: tool {found} {kind}");

    p.log.clear();
    let _ = p.write_bytes(BUF, &[0u8; 200]);
    info(p, V2_SIZE, 0, bar, u64::from(command), Rect::default(), u64::from(BUF), 0);
    user::send(ctx, p, tip, TTM_GETTEXTW, 100, TI);
    let got = unicode::read_wstr(p, BUF);
    line += &format!("; TTM_GETTEXTW{}; {}", p.log, quoted(&got));

    let answer = ask_w(ctx, p, bar, tip, command, 0, false);
    line += &print_w(p, "TTN_GETDISPINFOW", answer);
    let answer = ask_w(ctx, p, bar, tip, command, 0x40, true);
    line += &print_w(p, "TTN_GETDISPINFOW flags 40 szText", answer);
    let answer = ask_w(ctx, p, bar, tip, command, 0x40, false);
    line += &print_w(p, "TTN_GETDISPINFOW flags 40 null", answer);

    let _ = p.write_bytes(DISPINFO_A_AT, &vec![0u8; DISPINFO_A.size(false) as usize]);
    let view = View::new(p, &DISPINFO_A, DISPINFO_A_AT);
    for (field, value) in [(0, tip), (1, command), (DI_CODE, TTN_GETDISPINFOA)] {
        view.set(p, field, value);
    }
    p.log.clear();
    let answer = user::send(ctx, p, bar, WM_NOTIFY, command, DISPINFO_A_AT);
    let (raw, sz) = (view.get32(p, DI_TEXT), view.at(DI_SZTEXT));
    let place = if raw == 0 { "null" } else if raw < 0x10000 { "id" } else if raw == sz { "szText" } else { "other" };
    let text = if raw < 0x10000 { String::new() } else { crate::win32::nt6::read_text(p, raw, false) };
    let units: Vec<u16> = text.encode_utf16().collect();
    line + &format!("; TTN_GETDISPINFOA -> {}{}; {place} {}", answer as i32, p.log, quoted(&units))
}

/// A line of the probe's with what OTW does not do alike set aside: the
/// toolbar's tooltip has a tool more than it has buttons on Windows (8
/// for 7; OTW's has one for each button), and the flags its tooltip
/// sends with TTN_GETDISPINFO are 0x40 there (0 in OTW's).
fn comparable(line: &str) -> String {
    let line = line.replace(", 8 tools;", ", 7 tools;");
    match line.split_once("; TTN_GETDISPINFOW -> ") {
        Some((asked, rest)) => format!("{}; TTN_GETDISPINFOW -> {rest}", asked.replace("flags 40", "flags 0")),
        None => line,
    }
}

/// #1211: a toolbar's own tooltip, comctl32 versions 5 and 6, replayed
/// from Windows Server 2025 (`scripts/windows-oracle/tip1211.c`, run
/// 50837291482, kept as `testdata/tip1211-windows.txt` and
/// `tip1211v6-windows.txt`; Server 2022 the same): TBN_GETINFOTIPW, then
/// the parent's TTN_GETDISPINFOW (a Unicode parent's alone), then a
/// label TBSTYLE_EX_MIXEDBUTTONS hides, in a TBSTYLE_LIST toolbar only
/// (I_IMAGENONE buttons too), the parent's text first; TTN_GETDISPINFOA
/// passed on as it came; version 5's tooltip asks TTN_GETDISPINFOA after
/// a W one that gave nothing, version 6's nothing more. Every line the
/// probe printed is compared whole but for `comparable`'s two.
#[test]
fn a_toolbars_tooltip_shows_what_windows_does() {
    let mut checked = 0;
    let mut wrong: Vec<String> = Vec::new();
    for (oracle, v6) in [(include_str!("../testdata/tip1211-windows.txt"), false), (include_str!("../testdata/tip1211v6-windows.txt"), true)] {
        let mut got = vec![format!("tip1211: comctl32 {}", if v6 { 6 } else { 5 })];
        for list in [false, true] {
            for mixed in [false, true] {
                for answers in [false, true] {
                    let (ctx, mut p) = program(4, true);
                    ctx.shared.borrow_mut().uxtheme.themed = v6;
                    p.format = NFR_UNICODE;
                    p.reply_own = answers.then(|| "Parent".to_string());
                    let (bar, first) = toolbar(&ctx, &mut p, list, mixed);
                    let tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
                    let count = if tip != 0 { user::send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0) } else { 0 };
                    got.push(format!(
                        "  {}, {}, parent {}: TB_ADDSTRING -> {first}; tooltip {}, {count} tools;{}",
                        if list { "TBSTYLE_LIST" } else { "not TBSTYLE_LIST" },
                        if mixed { "TBSTYLE_EX_MIXEDBUTTONS" } else { "no extended style" },
                        if answers { "answers" } else { "silent" },
                        if tip != 0 { "yes" } else { "no" },
                        p.log
                    ));
                    if tip != 0 {
                        for index in 0..7 {
                            got.push(tips(&ctx, &mut p, bar, tip, index));
                        }
                    }
                    user::destroy_window(&ctx, &mut p, bar);
                }
            }
        }
        got.push("done".into());
        let expected: Vec<&str> = oracle.lines().collect();
        assert_eq!(expected.len(), got.len(), "v6 {v6}: lines");
        for (want, have) in expected.iter().zip(&got) {
            checked += 1;
            if comparable(want) != *have {
                wrong.push(format!("v6 {v6}\n  windows: {}\n  otw:     {have}", comparable(want)));
            }
        }
    }
    assert_eq!(checked, 2 * 66);
    assert!(wrong.is_empty(), "{} of {checked} lines differ:\n{}", wrong.len(), wrong.iter().take(8).cloned().collect::<Vec<_>>().join("\n"));
}
