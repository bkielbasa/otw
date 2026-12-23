//! Tests of Unicode text in the controls (#668).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::tests::*;

// ── #668: the EDIT control keeps Unicode text ──────────────────────

const POLISH: &str = "Zażółć 😀";

/// WM_SETTEXT and WM_GETTEXT from a W caller (SendMessageW,
/// SetWindowTextW, GetWindowTextW): the characters the code page lacks
/// come back whole; the ANSI text and its length have one byte a
/// UTF-16 unit ('?' for what the code page lacks), as an ANSI caller
/// sees it.
#[test]
fn an_edit_keeps_what_a_w_caller_gives_it_whole() {
    let ctx = with_controls();
    let mut memory = Sparse::default();
    let hwnd = sent_edit(&ctx, 0);
    write_wide(&mut memory, 0x2_3000, POLISH);
    call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, WM_SETTEXT, 0, 0x2_3000]);
    assert_eq!(kept(&ctx, hwnd), POLISH);
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().text, b"Zaz\xf3lc ??", "one ANSI byte a unit, best fits (#707)");
    assert_eq!(call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, WM_GETTEXT, 64, 0x2_4000]), 9);
    assert_eq!(read_wide(&mut memory, 0x2_4000), POLISH);
    assert_eq!(call_w(&ctx, &mut memory, "GetWindowTextLengthW", &[hwnd]), 9);
    // (No stale text for the next W caller.)
    assert!(ctx.shared.borrow().gui.wide_arg.is_none());

    write_wide(&mut memory, 0x2_3000, "Gęślą jaźń");
    call_w(&ctx, &mut memory, "SetWindowTextW", &[hwnd, 0x2_3000]);
    assert_eq!(kept(&ctx, hwnd), "Gęślą jaźń");
    assert_eq!(call_w(&ctx, &mut memory, "GetWindowTextW", &[hwnd, 0x2_5000, 64]), 10);
    assert_eq!(read_wide(&mut memory, 0x2_5000), "Gęślą jaźń");
    // GetWindowTextW cut to the buffer.
    call_w(&ctx, &mut memory, "GetWindowTextW", &[hwnd, 0x2_5100, 4]);
    assert_eq!(read_wide(&mut memory, 0x2_5100), "Gęś");

    // An ANSI caller gets the code page's form, with best fits for
    // what it lacks, as Windows' WideCharToMultiByte gives them (#707).
    let _ = memory.write_bytes(0x2_6000, &[0; 64]);
    user::send(&ctx, &mut memory, hwnd, WM_GETTEXT, 64, 0x2_6000);
    assert_eq!(read_cstr(&mut memory, 0x2_6000), b"Gesla jazn");
    // An ANSI caller's text through the code page (a W caller reads
    // its quotation mark as such).
    let _ = memory.write_bytes(0x2_6000, b"5 \x92\0");
    user::send(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x2_6000);
    assert_eq!(kept(&ctx, hwnd), "5 \u{2019}");
    call_w(&ctx, &mut memory, "GetWindowTextW", &[hwnd, 0x2_5000, 64]);
    assert_eq!(read_wide(&mut memory, 0x2_5000), "5 \u{2019}");
}

/// A Unicode program's own window procedure in between (WinForms'
/// TextBox: SendMessageW to its window, its procedure given the text
/// as UTF-16, CallWindowProcW on to the built-in EDIT): OTW's USER32
/// passes the text on as ANSI at each step, and the edit still gets
/// the UTF-16 text the outermost W caller gave, and gives its UTF-16
/// text back out through each step.
#[test]
fn text_passes_whole_through_a_unicode_procedure_to_the_edit_and_back() {
    use crate::win32::unicode::convert_message;
    let ctx = with_controls();
    let mut memory = Sparse::default();
    let hwnd = sent_edit(&ctx, 0);
    write_wide(&mut memory, 0x2_3000, POLISH);
    // SendMessageW -> (ANSI) -> the program's W procedure -> CallWindowProcW -> (ANSI) -> EDIT.
    let mut seen = String::new();
    convert_message(&ctx, &mut memory, false, hwnd, WM_SETTEXT, 0, 0x2_3000, |memory, wparam, ansi| {
        convert_message(&ctx, memory, true, hwnd, WM_SETTEXT, wparam, ansi, |memory, wparam, wide| {
            seen = String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, wide));
            convert_message(&ctx, memory, false, hwnd, WM_SETTEXT, wparam, wide, |memory, wparam, ansi| edit_proc(&ctx, memory, hwnd, WM_SETTEXT, wparam, ansi))
        })
    });
    assert_eq!(seen, POLISH, "the program's procedure sees the text whole");
    assert_eq!(kept(&ctx, hwnd), POLISH);
    assert!(ctx.shared.borrow().gui.wide_arg.is_none());

    // GetWindowTextW -> (ANSI) -> W procedure -> CallWindowProcW -> (ANSI) -> EDIT, and back.
    let got = convert_message(&ctx, &mut memory, false, hwnd, WM_GETTEXT, 64, 0x2_4000, |memory, wparam, ansi| {
        convert_message(&ctx, memory, true, hwnd, WM_GETTEXT, wparam, ansi, |memory, wparam, wide| {
            convert_message(&ctx, memory, false, hwnd, WM_GETTEXT, wparam, wide, |memory, wparam, ansi| edit_proc(&ctx, memory, hwnd, WM_GETTEXT, wparam, ansi))
        })
    });
    assert_eq!(got, 9);
    assert_eq!(read_wide(&mut memory, 0x2_4000), POLISH);
}

/// Typing: WM_CHAR's UTF-16 units (the keyboard's, a Unicode
/// window's), a surrogate pair as its two halves; Backspace, Delete
/// and the arrows take a pair as one character. 0x80-0x9F are an
/// ANSI program's code page bytes (its curly quotation marks).
#[test]
fn an_edit_takes_typed_unicode_characters_and_pairs_as_one() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = edit_with_font(&ctx, &mut memory, 0, 200, 20, 0, b"");
    for unit in units("Zażółć 😀") {
        edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, u32::from(unit), 1);
    }
    assert_eq!(kept(&ctx, hwnd), POLISH);
    // 'ă' (U+0103) is a letter, not Ctrl+C.
    edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x0103, 1);
    edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x92, 1);
    assert_eq!(kept(&ctx, hwnd), "Zażółć 😀ă\u{2019}");
    edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x08, 1);
    edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x08, 1);
    edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, 0x08, 1);
    assert_eq!(kept(&ctx, hwnd), "Zażółć ", "Backspace takes the emoji's two halves");
    for unit in units("😀x") {
        edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, u32::from(unit), 1);
    }
    // Home, then Right over "Zażółć " and the emoji in one step.
    edit_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x24, 0);
    for _ in 0..8 {
        edit_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x27, 0);
    }
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().control.caret, 9);
    edit_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x25, 0);
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().control.caret, 7);
    edit_proc(&ctx, &mut memory, hwnd, WM_KEYDOWN, 0x2E, 0);
    assert_eq!(kept(&ctx, hwnd), "Zażółć x", "Delete takes the pair");
}

/// The clipboard: WM_PASTE takes CF_UNICODETEXT whole; WM_COPY and
/// WM_CUT put CF_UNICODETEXT there (and its ANSI form for CF_TEXT
/// readers).
#[test]
fn an_edit_pastes_and_copies_unicode_text_whole() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = edit_with_font(&ctx, &mut memory, 0, 200, 20, 0, b"[]");
    crate::win32::clipboard::set_unicode_text(&ctx, &mut memory, 0, &units("Zażółć gęślą jaźń 😀\r\nsecond line"));
    edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 1, 1);
    edit_proc(&ctx, &mut memory, hwnd, 0x0302, 0, 0);
    assert_eq!(kept(&ctx, hwnd), "[Zażółć gęślą jaźń 😀]", "a single-line field takes the first line");

    crate::win32::clipboard::set_text(&ctx, &mut memory, 0, b"other");
    // Select "gęślą jaźń 😀" and copy it.
    edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 8, 21);
    edit_proc(&ctx, &mut memory, hwnd, 0x0301, 0, 0);
    assert_eq!(crate::win32::clipboard::get_unicode_text(&ctx, &mut memory), Some(units("gęślą jaźń 😀")));
    assert_eq!(crate::win32::clipboard::get_text(&ctx, &mut memory).map(|t| t[..5].to_vec()), Some(b"gesla".to_vec()), "best fits (#707)");
    // Cut, then paste back.
    edit_proc(&ctx, &mut memory, hwnd, 0x0300, 0, 0);
    assert_eq!(kept(&ctx, hwnd), "[Zażółć ]");
    edit_proc(&ctx, &mut memory, hwnd, 0x0302, 0, 0);
    assert_eq!(kept(&ctx, hwnd), "[Zażółć gęślą jaźń 😀]");
}

/// An ANSI program's edit keeps its bytes as they were: text set and
/// read back through WM_SETTEXT/WM_GETTEXT, EM_REPLACESEL and EM_GETLINE
/// unchanged, every code page byte included.
#[test]
fn an_ansi_edit_keeps_its_bytes() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let bytes: Vec<u8> = (0x20..=0xFFu8).collect();
    // (Multiline, scrolling sideways: one line.)
    let hwnd = edit_with_font(&ctx, &mut memory, 0x4 | 0x80, 400, 60, 0, &bytes);
    let end = bytes.len() as u32;
    edit_proc(&ctx, &mut memory, hwnd, 0x00B1, end, end);
    let _ = memory.write_bytes(0x2_5000, b"\x80\x9c!\0");
    edit_proc(&ctx, &mut memory, hwnd, 0x00C2, 0, 0x2_5000);
    let mut expected = bytes.clone();
    expected.extend_from_slice(b"\x80\x9c!");
    assert_eq!(edit_proc(&ctx, &mut memory, hwnd, WM_GETTEXT, 1000, 0x2_6000) as usize, expected.len());
    assert_eq!(read_cstr(&mut memory, 0x2_6000), expected);
    let _ = memory.write_bytes(0x2_7000, &500u16.to_le_bytes());
    let length = edit_proc(&ctx, &mut memory, hwnd, 0x00C4, 0, 0x2_7000) as usize;
    assert_eq!(memory.read_bytes(0x2_7000, length).unwrap(), expected);
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().text, expected);
}

/// #696: an ANSI program's edit (Windows 95 Notepad's) typed in under
/// the Polish layout gets each letter as GetMessageA gave the loop, a
/// Windows-1250 byte, and keeps the letter (as Wine's EDIT converts
/// WM_CHAR with the input code page); its ANSI text is in 1250 (what
/// Notepad saves); its copy puts the letters whole on the clipboard
/// (CF_UNICODETEXT, what Notepad++ pastes), CF_TEXT in 1250 and
/// CF_LOCALE Polish. Switched back to US (WM_INPUTLANGCHANGE), its
/// ANSI text is 1252's again, its letters still kept; a Unicode edit's
/// ANSI text stays 1252.
#[test]
fn an_ansi_edit_types_in_the_input_languages_code_page() {
    const WM_CHAR: u32 = 0x0102;
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    ctx.shared.borrow_mut().gui.keyboard_layout = crate::win32::kbdlayout::POLISH.hkl();
    let hwnd = edit_with_font(&ctx, &mut memory, 0x4, 200, 60, 0, b"");
    let typed = "ążźęóńćł Ś€";
    for c in typed.chars() {
        let byte = crate::win32::unicode::ansi_char_in(c as u32, 1250);
        edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, byte, 1);
    }
    assert_eq!(kept(&ctx, hwnd), typed);
    let ansi = b"\xB9\xBF\x9F\xEA\xF3\xF1\xE6\xB3 \x8C\x80";
    assert_eq!(edit_proc(&ctx, &mut memory, hwnd, WM_GETTEXT, 100, 0x2_6000), ansi.len() as u32);
    assert_eq!(read_cstr(&mut memory, 0x2_6000), ansi, "1250, as Notepad saves it");
    // Notepad's file read back: WM_SETTEXT of those bytes.
    let _ = memory.write_bytes(0x2_7000, &[&ansi[..], b"\0"].concat());
    edit_proc(&ctx, &mut memory, hwnd, WM_SETTEXT, 0, 0x2_7000);
    assert_eq!(kept(&ctx, hwnd), typed);
    // Ctrl+A, Ctrl+C.
    edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 0, u32::MAX);
    edit_proc(&ctx, &mut memory, hwnd, 0x0301, 0, 0);
    assert_eq!(crate::win32::clipboard::get_unicode_text(&ctx, &mut memory), Some(units(typed)), "whole");
    assert_eq!(crate::win32::clipboard::get_text(&ctx, &mut memory), Some(ansi.to_vec()), "CF_TEXT in 1250");
    let locale = crate::win32::clipboard::convert(crate::win32::clipboard::CF_LOCALE, &|cf| {
        ctx.shared.borrow().clipboard.entries.iter().find(|(f, _)| *f == crate::win32::clipboard::ClipFormat::Standard(cf)).map(|(_, b)| b.clone())
    });
    assert_eq!(locale, Some(0x0415u32.to_le_bytes().to_vec()), "CF_LOCALE: Polish");
    // US again: the letters stay; the ANSI text is 1252's.
    ctx.shared.borrow_mut().gui.keyboard_layout = crate::win32::kbdlayout::HKL_US;
    edit_proc(&ctx, &mut memory, hwnd, crate::win32::kbdapi::WM_INPUTLANGCHANGE, 0, crate::win32::kbdlayout::HKL_US);
    assert_eq!(kept(&ctx, hwnd), typed);
    assert_eq!(edit_proc(&ctx, &mut memory, hwnd, WM_GETTEXT, 100, 0x2_6000), ansi.len() as u32);
    assert_eq!(read_cstr(&mut memory, 0x2_6000), b"azze\xF3ncl S\x80", "best fits (#707)");
    // A Unicode edit keeps 1252 for its ANSI text whatever the layout.
    ctx.shared.borrow_mut().gui.keyboard_layout = crate::win32::kbdlayout::POLISH.hkl();
    let wide = edit_with_font(&ctx, &mut memory, 0x4, 200, 60, 0, b"");
    ctx.shared.borrow_mut().gui.window_mut(wide).unwrap().wide_created = true;
    for c in "ą€".chars() {
        edit_proc(&ctx, &mut memory, wide, WM_CHAR, c as u32, 1);
    }
    assert_eq!(kept(&ctx, wide), "ą€");
    assert_eq!(ctx.shared.borrow().gui.window(wide).unwrap().text, b"a\x80", "ą's best fit in 1252 (#707)");
}

/// EM_GETLINE and EM_REPLACESEL from a W caller: UTF-16 whole.
#[test]
fn em_getline_and_em_replacesel_pass_unicode_text_whole() {
    let ctx = with_controls();
    let mut memory = Sparse::default();
    let hwnd = sent_edit(&ctx, 0x4);
    write_wide(&mut memory, 0x2_3000, "Zażółć\r\njaźń 😀");
    call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, WM_SETTEXT, 0, 0x2_3000]);
    let _ = memory.write_bytes(0x2_4000, &64u16.to_le_bytes());
    let length = call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, 0x00C4, 1, 0x2_4000]);
    assert_eq!(length, 7);
    let line: Vec<u16> = memory.read_bytes(0x2_4000, 14).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(String::from_utf16_lossy(&line), "jaźń 😀");
    edit_proc(&ctx, &mut memory, hwnd, 0x00B1, 0, 0);
    write_wide(&mut memory, 0x2_3000, "Żółw ");
    call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, 0x00C2, 0, 0x2_3000]);
    assert_eq!(kept(&ctx, hwnd), "Żółw Zażółć\r\njaźń 😀");
}

// ── #675-#679: Unicode windows beyond the edit ─────────────────────

/// #675: IsWindowUnicode answers by the window's procedure: a
/// procedure of the program's that came through a W function
/// (RegisterClassW, SetWindowLongW), or a built-in control made by
/// CreateWindowExW, is Unicode; CreateWindowExA's control and an A
/// procedure are not.
#[test]
fn is_window_unicode_follows_the_procedure_and_its_maker() {
    use crate::win32::misc::is_window_unicode;
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let wide_edit = made(&ctx, &mut memory, true, "Edit", "", 0);
    let ansi_edit = made(&ctx, &mut memory, false, "Edit", "", 0);
    let wide_button = made(&ctx, &mut memory, true, "Button", "OK", 0);
    assert!(wide_edit != 0 && ansi_edit != 0 && wide_button != 0);
    assert!(is_window_unicode(&ctx, wide_edit), "CreateWindowExW's edit");
    assert!(is_window_unicode(&ctx, wide_button), "CreateWindowExW's button");
    assert!(!is_window_unicode(&ctx, ansi_edit), "CreateWindowExA's edit");
    assert!(!ctx.shared.borrow().gui.creating_wide, "the mark does not outlive the call");
    // Through the USER32 call, as a program makes it.
    let call = |memory: &mut Sparse, hwnd: u32| crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &crate::kernel::pe::ImportName::ByName("IsWindowUnicode".into()), &[hwnd], 0).map_or(9, |o| o.value);
    assert_eq!(call(&mut memory, wide_edit), 1);
    assert_eq!(call(&mut memory, ansi_edit), 0);
    assert_eq!(call(&mut memory, 0x9999), 0, "no such window");
    // A program's procedures: a W class's, an A class's.
    const W_PROC: u32 = 0x40_9100;
    const A_PROC: u32 = 0x40_9200;
    const SUBCLASS: u32 = 0x40_9300;
    crate::win32::unicode::mark_unicode(&ctx, W_PROC);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x60, wndproc: W_PROC, ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x64, wndproc: A_PROC, ..Default::default() });
    assert!(is_window_unicode(&ctx, 0x60));
    assert!(!is_window_unicode(&ctx, 0x64));
    // Subclassed with SetWindowLongW(GWL_WNDPROC): Unicode now.
    call_w(&ctx, &mut memory, "SetWindowLongW", &[0x64, (-4i32) as u32, SUBCLASS]);
    assert_eq!(ctx.shared.borrow().gui.window(0x64).unwrap().wndproc, SUBCLASS);
    assert!(is_window_unicode(&ctx, 0x64));
    // ... and CreateWindowExA's edit subclassed so by a Unicode
    // program (WinForms' NativeWindow).
    call_w(&ctx, &mut memory, "SetWindowLongW", &[ansi_edit, (-4i32) as u32, SUBCLASS]);
    assert!(is_window_unicode(&ctx, ansi_edit));
}

/// #729: DefWindowProc answers WM_NOTIFYFORMAT as the window takes its
/// text (NFR_UNICODE or NFR_ANSI): a tooltip asks its tools' windows
/// which TTN_GETDISPINFO to send.
#[test]
fn def_window_proc_answers_notifyformat_by_the_windows_character_set() {
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let wide_edit = made(&ctx, &mut memory, true, "Edit", "", 0);
    let ansi_edit = made(&ctx, &mut memory, false, "Edit", "", 0);
    assert_eq!(crate::win32::user::def_window_proc(&ctx, &mut memory, wide_edit, 0x0055, 0, 3), 2);
    assert_eq!(crate::win32::user::def_window_proc(&ctx, &mut memory, ansi_edit, 0x0055, 0, 3), 1);
}

const POLISH_TITLE: &str = "Zażółć gęślą jaźń 😀";

/// #677: a window's title and a static's or button's text given by a
/// W caller (SetWindowTextW, CreateWindowExW) come back whole through
/// GetWindowTextW and WM_GETTEXT; GetWindowTextLengthW counts its
/// UTF-16 units; an ANSI caller gets the code page's form, with best
/// fits for what it lacks (#707).
#[test]
fn titles_and_static_and_button_text_keep_unicode() {
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    for class in ["Static", "Button", "Frame"] {
        let hwnd = made(&ctx, &mut memory, true, class, POLISH_TITLE, 0);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().title, POLISH_TITLE, "{class}: CreateWindowExW's title whole");
        assert_eq!(get_text_w(&ctx, &mut memory, hwnd), POLISH_TITLE, "{class}");
        set_text_w(&ctx, &mut memory, hwnd, "Gęślą");
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().title, "Gęślą", "{class}: SetWindowTextW's");
        assert_eq!(get_text_w(&ctx, &mut memory, hwnd), "Gęślą", "{class}");
        set_text_w(&ctx, &mut memory, hwnd, POLISH_TITLE);
        assert_eq!(call_w(&ctx, &mut memory, "GetWindowTextLengthW", &[hwnd]), 20, "{class}: UTF-16 units");
        // SendMessageW(WM_GETTEXT), cut to the buffer.
        assert_eq!(call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, WM_GETTEXT, 7, 0x2_9100]), 6);
        assert_eq!(read_wide(&mut memory, 0x2_9100), "Zażółć", "{class}");
        // An ANSI caller: the code page's form, best fits (#707).
        let _ = memory.write_bytes(0x2_9200, &[0; 64]);
        user::send(&ctx, &mut memory, hwnd, WM_GETTEXT, 64, 0x2_9200);
        assert_eq!(read_cstr(&mut memory, 0x2_9200), b"Zaz\xf3lc gesla jazn ??", "{class}: best fits (#707)");
    }
    // A top-level window's title is what the taskbar and caption show
    // (the desktop passes `title` on) and what another process's
    // FindWindowW looks for.
    let (me, other) = crate::win32::kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    ctx.shared.borrow_mut().pid = me;
    write_wide(&mut memory, 0x2_8000, "Frame");
    write_wide(&mut memory, 0x2_8800, POLISH_TITLE);
    let frame = call_w(&ctx, &mut memory, "CreateWindowExW", &[0, 0x2_8000, 0x2_8800, WS_VISIBLE, 0, 0, 200, 100, 0, 0, 0, 0]);
    assert_eq!(ctx.shared.borrow().gui.window(frame).unwrap().title, POLISH_TITLE);
    crate::win32::kobj::with(|k| k.add_window(frame, me));
    assert_eq!(crate::win32::kobj::with(|k| k.find_top_level(other, 0, false, None, Some(POLISH_TITLE))), frame);
    crate::win32::kobj::with(|k| {
        k.end(me, 0);
        k.end(other, 0);
    });
    // An ANSI program's titles keep their bytes (its quotation mark
    // as such).
    let ansi = made(&ctx, &mut memory, false, "Static", "", 0);
    let _ = memory.write_bytes(0x2_9300, b"It\x92s \xe9t\xe9\0");
    crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", crate::kernel::pe::ImportName::named("SetWindowTextA"), &[ansi, 0x2_9300], 0);
    user::send(&ctx, &mut memory, ansi, WM_GETTEXT, 64, 0x2_9400);
    assert_eq!(read_cstr(&mut memory, 0x2_9400), b"It\x92s \xe9t\xe9");
    assert_eq!(get_text_w(&ctx, &mut memory, ansi), "It\u{2019}s été");
    assert!(ctx.shared.borrow().gui.wide_arg.is_none());
}

/// #677: LB_ADDSTRING and CB_ADDSTRING from a W caller keep their
/// items whole: LB_GETTEXT, CB_GETLBTEXT and the combo's field (its
/// WM_GETTEXT once an item is chosen) give them back; LB_FINDSTRING
/// tells apart items that differ only outside the code page. ANSI
/// callers get the code page's form and their bytes back.
#[test]
fn list_and_combo_boxes_keep_unicode_items() {
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let list = made(&ctx, &mut memory, true, "ListBox", "", 0);
    let combo = made(&ctx, &mut memory, true, "ComboBox", "", 3); // CBS_DROPDOWNLIST
    let send_w = |memory: &mut Sparse, hwnd: u32, msg: u32, wparam: u32, text: &str| {
        write_wide(memory, 0x2_3000, text);
        call_w(&ctx, memory, "SendMessageW", &[hwnd, msg, wparam, 0x2_3000])
    };
    for (hwnd, add, get, find_exact) in [(list, 0x0180, 0x0189, 0x01A2), (combo, 0x0143, 0x0148, 0x0158)] {
        assert_eq!(send_w(&mut memory, hwnd, add, 0, POLISH_TITLE), 0);
        assert_eq!(send_w(&mut memory, hwnd, add, 0, "Zaźółć"), 1);
        assert_eq!(send_w(&mut memory, hwnd, add, 0, "Żółw"), 2);
        let _ = memory.write_bytes(0x2_9000, &[0; 128]);
        assert_eq!(call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, get, 0, 0x2_9000]), 20, "{hwnd:#x}: its length in UTF-16 units");
        assert_eq!(read_wide(&mut memory, 0x2_9000), POLISH_TITLE);
        call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, get, 1, 0x2_9000]);
        assert_eq!(read_wide(&mut memory, 0x2_9000), "Zaźółć");
        // "Zażółć" and "Zaźółć" are both "Za?ó??" in the code page.
        assert_eq!(send_w(&mut memory, hwnd, find_exact, u32::MAX, "Zaźółć"), 1, "{hwnd:#x}: LB/CB_FINDSTRINGEXACT");
        assert_eq!(send_w(&mut memory, hwnd, find_exact, u32::MAX, "zaźółć"), 1, "ASCII letters in any case");
        assert_eq!(send_w(&mut memory, hwnd, find_exact - if hwnd == list { 0x13 } else { 0xC }, u32::MAX, "Żół"), 2, "{hwnd:#x}: LB/CB_FINDSTRING, a prefix");
        // An ANSI caller.
        let _ = memory.write_bytes(0x2_9000, &[0; 128]);
        user::send(&ctx, &mut memory, hwnd, get, 2, 0x2_9000);
        assert_eq!(read_cstr(&mut memory, 0x2_9000), b"?\xf3?w", "{hwnd:#x}: an ANSI caller, the code page's form");
        let _ = memory.write_bytes(0x2_9100, b"caf\xe9 \x93x\x94\0");
        user::send(&ctx, &mut memory, hwnd, add, 0, 0x2_9100);
        user::send(&ctx, &mut memory, hwnd, get, 3, 0x2_9200);
        assert_eq!(read_cstr(&mut memory, 0x2_9200), b"caf\xe9 \x93x\x94", "{hwnd:#x}: an ANSI program's bytes");
        call_w(&ctx, &mut memory, "SendMessageW", &[hwnd, get, 3, 0x2_9000]);
        assert_eq!(read_wide(&mut memory, 0x2_9000), "café \u{201C}x\u{201D}");
    }
    // The combo's field shows the chosen item whole.
    call_w(&ctx, &mut memory, "SendMessageW", &[combo, 0x014E, 0, 0]); // CB_SETCURSEL
    assert_eq!(get_text_w(&ctx, &mut memory, combo), POLISH_TITLE);
    call_w(&ctx, &mut memory, "SendMessageW", &[combo, 0x014E, 1, 0]);
    assert_eq!(get_text_w(&ctx, &mut memory, combo), "Zaźółć");
    // GetDlgItemTextW of the combo, as a dialog reads it.
    ctx.shared.borrow_mut().gui.window_mut(combo).unwrap().id = 7;
    call_w(&ctx, &mut memory, "GetDlgItemTextW", &[0x20, 7, 0x2_9500, 64]);
    assert_eq!(read_wide(&mut memory, 0x2_9500), "Zaźółć");
}

/// #676, #677: a drop-down combo's field takes typed UTF-16
/// characters (the keyboard's, a Unicode window's), Backspace a
/// surrogate pair whole; SetWindowTextW sets it whole.
#[test]
fn a_combo_boxs_field_takes_typed_unicode() {
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let combo = made(&ctx, &mut memory, true, "ComboBox", "", 2); // CBS_DROPDOWN
    for unit in units("Gęś 😀") {
        call_w(&ctx, &mut memory, "SendMessageW", &[combo, WM_CHAR, u32::from(unit), 1]);
    }
    assert_eq!(get_text_w(&ctx, &mut memory, combo), "Gęś 😀");
    call_w(&ctx, &mut memory, "SendMessageW", &[combo, WM_CHAR, 0x08, 1]);
    assert_eq!(get_text_w(&ctx, &mut memory, combo), "Gęś ", "Backspace takes the pair");
    // An ANSI program's curly quotation mark (its code page's byte).
    user::send(&ctx, &mut memory, combo, WM_CHAR, 0x92, 1);
    assert_eq!(get_text_w(&ctx, &mut memory, combo), "Gęś \u{2019}");
    set_text_w(&ctx, &mut memory, combo, POLISH_TITLE);
    assert_eq!(get_text_w(&ctx, &mut memory, combo), POLISH_TITLE);
}

/// #677: a check box's, a group box's and a push button's labels, a
/// list box's items and a combo box's field are drawn with the
/// characters themselves in the control's TrueType font: text the
/// code page lacks ("ЖЖЖЖЖЖ") is as wide as the font makes it, not
/// as wide as "??????".
#[test]
fn controls_draw_unicode_text_in_their_truetype_font() {
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let Some((font, face)) = dejavu(&ctx) else { return };
    let label = "ЖЖЖЖЖЖ";
    let width: i32 = label.chars().map(|c| face.char_advance(c as u32)).sum();
    assert!(width - 6 * face.char_advance(u32::from('?')) > 12, "{width}: wider than the '?'s");
    let check = made(&ctx, &mut memory, true, "Button", label, 3);
    let group = made(&ctx, &mut memory, true, "Button", label, 7);
    let list = made(&ctx, &mut memory, true, "ListBox", "", 0x40);
    let combo = made(&ctx, &mut memory, true, "ComboBox", "", 3);
    let places = [(check, 10, 15), (group, 40, 40), (list, 100, 40), (combo, 150, 30)];
    for (hwnd, y, height) in places {
        let mut shared = ctx.shared.borrow_mut();
        let w = shared.gui.window_mut(hwnd).unwrap();
        (w.y, w.height, w.font, w.visible) = (y, height, font, true);
    }
    write_wide(&mut memory, 0x2_3000, label);
    call_w(&ctx, &mut memory, "SendMessageW", &[list, 0x0180, 0, 0x2_3000]);
    call_w(&ctx, &mut memory, "SendMessageW", &[combo, 0x0143, 0, 0x2_3000]);
    call_w(&ctx, &mut memory, "SendMessageW", &[combo, 0x014E, 0, 0]);
    let get_dc = |memory: &mut Sparse, hwnd: u32| crate::win32::user::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[hwnd], 0).unwrap().value;
    for hwnd in [check, group] {
        let hdc = get_dc(&mut memory, hwnd);
        paint_button(&ctx, &mut memory, hwnd, hdc);
    }
    let hdc = get_dc(&mut memory, list);
    listbox_paint(&ctx, &mut memory, list, hdc);
    let hdc = get_dc(&mut memory, combo);
    combo_paint(&ctx, &mut memory, combo, hdc);
    let shared = ctx.shared.borrow();
    let surface = shared.gdi.surfaces.get(&0x20).unwrap();
    // The rightmost dark (text) pixel in rows top..bottom, from `from`
    // to the control's right (the combo's: left of its button): a
    // smoothed pixel of level 12 or more (`ttfont::smoothed_alpha`),
    // not the group box's grey frame.
    let right = |from: i32, top: i32, bottom: i32, to: i32| {
        (from..to).rev().find(|&x| (top..bottom).any(|y| surface.get(x, y).is_some_and(|c| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 430)))
    };
    // The check box's label starts 17 pixels in, the group box's 9, the
    // list's items 2, the combo's field 4 (inside its sunken frame).
    for (name, left, top, bottom) in [("check box", 10 + 17, 10, 25), ("group box", 10 + 9, 40, 40 + 19), ("list box", 10 + 2, 100, 100 + 19), ("combo box", 10 + 4, 153, 150 + 17)] {
        let to = if name == "combo box" { 10 + 250 - 20 } else { 300 };
        let end = right(left + 1, top, bottom, to).unwrap_or(0);
        assert!((left + width - 4..=left + width).contains(&end), "{name}'s text ends at {end}, {width} pixels from {left}");
    }
}

/// #677: a dialog template's strings are UTF-16: a control's text and
/// the dialog's title are kept whole (their ANSI form as before), and
/// a window made with such a title keeps it.
#[test]
fn a_dialog_templates_text_is_kept_whole() {
    let mut t = Vec::new();
    t.extend_from_slice(&0x80C8_0000u32.to_le_bytes()); // style
    t.extend_from_slice(&0u32.to_le_bytes());
    for value in [1u16, 0, 0, 100, 60, 0, 0] {
        t.extend_from_slice(&value.to_le_bytes());
    }
    t.extend(wide_z("Zażółć"));
    while t.len() % 4 != 0 {
        t.push(0);
    }
    t.extend_from_slice(&0x5000_0000u32.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes());
    for value in [7u16, 7, 50, 14, 1] {
        t.extend_from_slice(&value.to_le_bytes());
    }
    t.extend_from_slice(&0xFFFFu16.to_le_bytes());
    t.extend_from_slice(&0x0082u16.to_le_bytes()); // Static
    t.extend(wide_z("Gęślą \u{2019}"));
    t.extend_from_slice(&0u16.to_le_bytes());
    let template = parsed(&t);
    assert_eq!(template.title, b"Za?\xf3??", "the ANSI form as before");
    assert_eq!(String::from_utf16_lossy(&template.title_wide), "Zażółć");
    assert_eq!(template.items[0].title, b"G??l? ?");
    assert_eq!(String::from_utf16_lossy(&template.items[0].title_wide), "Gęślą \u{2019}");
    // Plain Latin-1 needs no UTF-16 copy.
    assert!(parsed(&dialog_template(0, false, None)).items[0].title_wide.is_empty());
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let item = &template.items[0];
    let params = CreateParams { class: "Static".into(), title: item.title.clone(), title_wide: Some(item.title_wide.clone()), style: WS_CHILD, parent: 0x20, width: 50, height: 14, ..CreateParams::default() };
    let hwnd = user::create_window(&ctx, &mut memory, params);
    assert_eq!(get_text_w(&ctx, &mut memory, hwnd), "Gęślą \u{2019}");
    let params = CreateParams { class: "Edit".into(), title: item.title.clone(), title_wide: Some(item.title_wide.clone()), style: WS_CHILD, parent: 0x20, width: 50, height: 14, ..CreateParams::default() };
    let edit = user::create_window(&ctx, &mut memory, params);
    assert_eq!(kept(&ctx, edit), "Gęślą \u{2019}");
}

/// #862 (Windows Server 2022 and 2025, run 50366315121): an edit
/// made with WS_BORDER drops the style (50000080 of 50800080) and
/// keeps its whole window as its client area, 150 x 24, drawing the
/// border there; with WS_EX_CLIENTEDGE too it keeps the style and
/// the border is the window's (a client area 144 x 18).
#[test]
fn an_edit_made_with_ws_border_draws_it_in_its_client_area() {
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let mut make = |ex_style: u32| {
        let params = CreateParams { class: "Edit".into(), style: WS_CHILD | 0x0080_0080, ex_style, parent: 0x20, width: 150, height: 24, ..CreateParams::default() };
        let hwnd = user::create_window(&ctx, &mut memory, params);
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(hwnd).unwrap();
        (w.style & 0x0080_0000 != 0, w.control.border, client_size(w))
    };
    assert_eq!(make(0), (false, true, (150, 24)));
    assert_eq!(make(0x200), (true, false, (144, 18)));
}

/// #678: a Unicode edit's EM_GETHANDLE buffer holds its text as
/// UTF-16, and EM_SETHANDLE takes UTF-16; an ANSI edit's holds its
/// bytes, as before.
#[test]
fn em_gethandle_of_a_unicode_edit_holds_utf16() {
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let wide = made(&ctx, &mut memory, true, "Edit", POLISH_TITLE, 0x4);
    let handle = call_w(&ctx, &mut memory, "SendMessageW", &[wide, 0x00BD, 0, 0]);
    assert_ne!(handle, 0);
    // The handle is a moveable HLOCAL: the text is where LocalLock
    // says (#661).
    let locked = |ctx: &ApiContext, handle: u32| ctx.shared.borrow().heap.global_data(handle).unwrap().0;
    assert_eq!(read_wide(&mut memory, locked(&ctx, handle)), POLISH_TITLE);
    // A document handed over in a buffer of WCHARs (several pages).
    let document: String = "Gęślą jaźń 😀\r\n".repeat(400);
    let buffer = ctx.shared.borrow_mut().heap.alloc(document.len() as u32 * 2 + 2).unwrap();
    write_wide(&mut memory, buffer, &document);
    call_w(&ctx, &mut memory, "SendMessageW", &[wide, 0x00BC, buffer, 0]);
    assert_eq!(kept(&ctx, wide), document);
    let handle = call_w(&ctx, &mut memory, "SendMessageW", &[wide, 0x00BD, 0, 0]);
    assert_eq!(crate::win32::unicode::read_long_wstr(&mut memory, locked(&ctx, handle)), units(&document));
    // An ANSI edit: bytes.
    let ansi = made(&ctx, &mut memory, false, "Edit", "caf\u{e9}", 0x4);
    let handle = user::send(&ctx, &mut memory, ansi, 0x00BD, 0, 0);
    assert_eq!(read_cstr(&mut memory, locked(&ctx, handle)), b"caf\xe9");
    let _ = memory.write_bytes(0x2_9600, b"na\xefve \x93q\x94\0");
    user::send(&ctx, &mut memory, ansi, 0x00BC, 0x2_9600, 0);
    assert_eq!(ctx.shared.borrow().gui.window(ansi).unwrap().text, b"na\xefve \x93q\x94");
}

/// #679: WM_SETTEXT and WM_GETTEXT a W caller of another process
/// sends to this process's edit come and go as UTF-16 whole; an ANSI
/// sender gets the code page's form.
#[test]
fn settext_and_gettext_from_another_process_keep_unicode() {
    use crate::win32::xmsg::{self, Kind, Message};
    let (owner, other) = crate::win32::kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let receiver = unicode_ctx();
    receiver.shared.borrow_mut().pid = owner;
    let mut memory = Sparse::default();
    let edit = made(&receiver, &mut memory, true, "Edit", "", 0);
    // Its handle in the receiver's range, known to the other process.
    let hwnd = crate::win32::kobj::window_slot(owner) << crate::win32::kobj::HWND_SLOT_SHIFT | 0x1000;
    {
        let mut shared = receiver.shared.borrow_mut();
        let w = shared.gui.window_mut(edit).unwrap();
        w.hwnd = hwnd;
        w.thread = memory.current_thread();
    }
    crate::win32::kobj::with(|k| k.add_window(hwnd, owner));
    // The sender's memory: its text and its buffer.
    let mut sender = Sparse::default();
    write_wide(&mut sender, 0x5000, POLISH_TITLE);
    let mut read = |at: u32, len: u32| sender.read_bytes(at, len as usize);
    for wide in [true, false] {
        let message = |msg: u32, wparam: u32, data| Message { id: 0, high: (0, 0), from: other, thread: 1, hwnd, message: msg, wparam, lparam: 0x6000, wide, kind: Kind::Sent, data };
        if wide {
            let data = xmsg::marshal(WM_SETTEXT, 0, 0x5000, true, false, &mut read);
            let id = xmsg::deliver_to(owner, message(WM_SETTEXT, 0, data));
            assert!(crate::win32::user::deliver_sent(&receiver, &mut memory));
            assert_eq!(xmsg::take_answer(id).map(|r| r.result), Some(1));
            assert_eq!(kept(&receiver, hwnd), POLISH_TITLE, "the sender's text whole");
        }
        let data = xmsg::marshal(WM_GETTEXT, 64, 0x6000, wide, false, &mut read);
        let id = xmsg::deliver_to(owner, message(WM_GETTEXT, 64, data));
        assert!(crate::win32::user::deliver_sent(&receiver, &mut memory));
        let reply = xmsg::take_answer(id).unwrap();
        assert_eq!(reply.result, 20);
        let back = reply.data.unwrap();
        if wide {
            let got: Vec<u16> = back.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            assert_eq!(String::from_utf16_lossy(&got), POLISH_TITLE, "the receiver's text whole");
        } else {
            assert_eq!(&back[..21], b"Zaz\xf3lc gesla jazn ??\0", "an ANSI sender: the code page's form, best fits (#707)");
        }
    }
    crate::win32::kobj::with(|k| k.end(owner, 0));
}

/// The edit draws and measures the characters the code page lacks in
/// its TrueType font: a character wider than '?' moves the caret
/// further.
#[test]
fn an_edit_measures_unicode_characters_in_its_truetype_font() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let Some((handle, font)) = dejavu(&ctx) else { return };
    let hwnd = edit_with_font(&ctx, &mut memory, 0, 300, 30, handle, b"");
    for unit in units("Ж?") {
        edit_proc(&ctx, &mut memory, hwnd, WM_CHAR, u32::from(unit), 1);
    }
    let x = |memory: &mut Sparse, index: u32| edit_proc(&ctx, memory, hwnd, 0x00D6, index, 0) as u16 as i32;
    let (zhe, question) = (x(&mut memory, 1) - x(&mut memory, 0), font.char_advance(u32::from('?')));
    assert_eq!(zhe, font.char_advance(0x416), "Ж measured as itself");
    assert_ne!(zhe, question);
}

// ── #1588, #1589: an EDIT asked through the other form ─────────────

/// A message sent to `hwnd` by SendMessageW (`wide`) or SendMessageA.
fn sent_in(ctx: &ApiContext, memory: &mut Sparse, wide: bool, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u32 {
    let args = [hwnd, message, wparam, lparam];
    if wide {
        call_w(ctx, memory, "SendMessageW", &args)
    } else {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", crate::kernel::pe::ImportName::named("SendMessageA"), &args, 0).map_or(0, |o| o.value)
    }
}

/// OTW's EDIT is a Unicode window when CreateWindowExW made it and an
/// ANSI one when CreateWindowExA did (IsWindowUnicode), as Windows' are.
/// Asked through the other form it answers as the probe's real EDIT
/// controls did (scripts/windows-oracle/xmsg1537.c round 1589, run
/// 51300604713, the `L` lines to edw67 and eda67 in 1252): EM_SETSEL's
/// positions reach it counted in its form, cut at its text's end, -1 and
/// -2 as they are (0, -1 selects all; -1 first leaves the selection and
/// puts the caret at its end), and its own form's EM_GETSEL reads the
/// selection back; a length asked by the other form is counted in it.
#[test]
fn an_edit_asked_through_the_other_form_selects_as_on_windows() {
    const ROUND: &str = include_str!("../testdata/xmsg1537-r1589-windows.txt");
    const TEXTS: [&str; 3] = ["Hello 1567", "Caf\u{e9} \u{e0}\u{fc}", "\u{65e5}\u{672c}\u{8a9e} \u{17c}"];
    const EM_GETSEL: u32 = 0x00B0;
    const EM_SETSEL: u32 = 0x00B1;
    const WM_GETTEXTLENGTH: u32 = 0x000E;
    const PAIR: u32 = 0x2_A000;
    let ctx = unicode_ctx();
    let mut memory = Sparse::default();
    let style = 0x0004 | 0x0040;
    let edits = [("edw67", true, made(&ctx, &mut memory, true, "Edit", "", style)), ("eda67", false, made(&ctx, &mut memory, false, "Edit", "", style))];
    for &(_, wide, hwnd) in &edits {
        let unicode = crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", crate::kernel::pe::ImportName::named("IsWindowUnicode"), &[hwnd], 0).map_or(0, |o| o.value);
        assert_eq!(unicode, u32::from(wide));
    }
    let mut replayed = 0;
    for line in ROUND.lines().take_while(|l| !l.starts_with("r67 C fill 0")) {
        if let Some(rest) = line.strip_prefix("r89 L fill ") {
            let k: usize = rest.split_whitespace().next().unwrap().parse().unwrap();
            let twice = format!("{0}\r\n{0}", TEXTS[k]);
            for &(_, wide, hwnd) in &edits {
                if wide {
                    write_wide(&mut memory, 0x2_3000, &twice);
                } else {
                    memory.write_bytes(0x2_3000, &[crate::win32::unicode::string_to_ansi(&twice).as_slice(), b"\0"].concat()).unwrap();
                }
                sent_in(&ctx, &mut memory, wide, hwnd, 0x000C, 0, 0x2_3000);
                let count = twice.encode_utf16().count() as u32;
                assert_eq!(sent_in(&ctx, &mut memory, !wide, hwnd, WM_GETTEXTLENGTH, 0, 0), count, "the other form's length");
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("r89 L send EM_SETSEL to ") else { continue };
        let words: Vec<&str> = rest.split_whitespace().collect();
        let Some(&(_, own, hwnd)) = edits.iter().find(|e| e.0 == words[0]) else { continue };
        let wide = words[2] == "W";
        let value = |key: &str| line.split_whitespace().find_map(|w| w.strip_prefix(key)).unwrap().trim_end_matches(':').parse::<i32>().unwrap() as u32;
        let (wparam, lparam) = (value("wp="), value("lp="));
        let mut selected = |sender: bool| {
            sent_in(&ctx, &mut memory, own, hwnd, EM_SETSEL, 2, 5);
            // (Windows' multiline EDIT answers 1, OTW's 0: #1606.)
            sent_in(&ctx, &mut memory, sender, hwnd, EM_SETSEL, wparam, lparam);
            sent_in(&ctx, &mut memory, own, hwnd, EM_GETSEL, PAIR, PAIR + 4);
            format!("sel={}..{}", memory.read_u32(PAIR).unwrap(), memory.read_u32(PAIR + 4).unwrap())
        };
        let (theirs, ours) = (selected(wide), selected(own));
        assert_eq!(theirs, ours, "the other form as the edit's own: {line}");
        // (OTW's EDIT takes a start below 0 as 0, Windows' leaves the
        // selection: #1606.)
        if wparam as i32 >= 0 {
            assert_eq!(theirs, words[6], "{line}");
        }
        replayed += 1;
    }
    assert_eq!(replayed, 2 * 2 * 33 * 3);
}
