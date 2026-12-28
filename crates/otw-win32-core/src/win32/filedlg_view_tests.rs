//! Tests of the Explorer-style file dialog's folder view (#2361): its
//! views' menu, the name typed for a new folder and the bars' tooltips,
//! as Windows' own dialog has them (`testdata/filedlg2361-windows.txt`,
//! groups views, newdir and tips, printed by
//! `scripts/windows-oracle/filedlg2361.c`). The list view itself is the
//! comctl crate's; here a procedure of the test's stands in its place
//! and says what it was sent.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2361-windows.txt");
/// Where the tests write a notification's structure.
pub(super) const NOTE: u32 = 0x6_0000;
pub(super) const TEXT: u32 = 0x6_1000;

pub(super) type Sent = std::rc::Rc<std::cell::RefCell<Vec<(u32, u32, u32)>>>;
pub(super) type Heard = std::rc::Rc<std::cell::RefCell<Vec<i32>>>;

/// What the list view of the test answers: LVM_GETNEXTITEM by its
/// `selected` item, LVM_SETVIEW as the list of the process's comctl32
/// (version 6: 1; version 5, which has none: 0). The dialog with the real
/// list is in the comctl crate's `comctl32::tests::list_filedlg_view`.
#[derive(Clone, Default)]
pub(super) struct List {
    /// The messages it was sent since the dialog came up: (message,
    /// wParam, lParam).
    pub(super) sent: Sent,
    pub(super) selected: std::rc::Rc<std::cell::Cell<i32>>,
}

/// An Explorer-style dialog with a hook showing `folder` of `drive`'s
/// context: the dialog, what its hook hears (WM_NOTIFY codes) and its
/// list view.
pub(super) fn dialog(ctx: &ApiContext, memory: &mut Memory, folder: &str) -> (u32, Heard, List) {
    ofn(memory, true, "", folder, 1);
    set_flags(memory, 0x8_0024);
    View::new(memory, &OPENFILENAME, OFN).set(memory, 18, HOOK);
    let request = read_request(ctx, memory, OFN, false, true);
    let hwnd = open(ctx, memory, &request, 0).unwrap().0;
    let list = list_of(ctx, hwnd);
    assert_ne!(list, 0, "the dialog has a list view");
    ctx.shared.borrow_mut().gui.window_mut(list).unwrap().wndproc = HOOK;
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let (heard, state) = (Heard::default(), List::default());
    state.selected.set(-1);
    {
        let (heard, state) = (heard.clone(), state.clone());
        memory.hook = Some(Box::new(move |memory: &mut Memory, [to, msg, wparam, lparam]| {
            if to != list {
                if msg == WM_NOTIFY {
                    heard.borrow_mut().push(memory.read_u32(lparam + 2 * memory.ptr).unwrap() as i32);
                }
                return 0;
            }
            state.sent.borrow_mut().push((msg, wparam, lparam));
            match msg {
                // (From -1: the selected item; after it: no other.)
                LVM_GETNEXTITEM if wparam == u32::MAX => state.selected.get() as u32,
                LVM_GETNEXTITEM => u32::MAX,
                LVM_SETVIEW => u32::from(v6),
                _ => 0,
            }
        }));
    }
    (hwnd, heard, state)
}

/// A folder with two folders and three files, as the probe's.
fn folders(drive: &crate::win32::crt::TestDir) {
    for folder in ["fd2361/a/deep", "fd2361/a/other", "fd2361/new"] {
        std::fs::create_dir_all(drive.join(folder)).unwrap();
    }
    for file in ["big.txt", "one.txt", "two.txt"] {
        std::fs::write(drive.join("fd2361/a").join(file), b"x").unwrap();
    }
}

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap() + label.len()..].split_whitespace().next().unwrap()
}

fn quoted<'a>(line: &'a str, after: &str) -> &'a str {
    line[line.find(after).unwrap() + after.len()..].split('"').nth(1).unwrap()
}

/// A kept `menu item` line as (index, id, separator, checked, greyed,
/// text).
fn menu_line(line: &str) -> (usize, u32, bool, bool, bool, String) {
    let kind = u32::from_str_radix(word(line, "type "), 16).unwrap();
    let state = u32::from_str_radix(word(line, "state "), 16).unwrap();
    (word(line, "menu item ").trim_end_matches(':').parse().unwrap(), word(line, "id ").parse().unwrap(), kind & 0x800 != 0, state & 0x8 != 0, state & 0x1 != 0, quoted(line, "text ").to_string())
}

/// The menu of OTW's dialog agrees with the kept lines of one of
/// Windows' menus: every item printed is as printed, and (where the
/// first lines of a menu were left out) the others are neither checked
/// nor greyed.
fn assert_menu(ctx: &ApiContext, hwnd: u32, lines: &[&str], what: &str) {
    let ours = menu_items(ctx, hwnd);
    let kept: Vec<_> = lines.iter().map(|l| menu_line(l)).collect();
    for (index, item) in ours.iter().enumerate() {
        match kept.iter().find(|line| line.0 == index) {
            Some(line) => {
                assert_eq!((item.id, item.separator, item.checked, item.greyed), (line.1, line.2, line.3, line.4), "{what}: item {index}");
                assert_eq!(item.text, line.5, "{what}: item {index}");
            }
            None => assert!(!item.checked && !item.greyed, "{what}: item {index} is plain"),
        }
    }
}

/// The lines of group views after the line that starts with `from`,
/// while they are a menu's items.
fn menu_after(from: &str) -> Vec<&'static str> {
    WINDOWS.lines().skip_while(|l| !l.starts_with(from)).skip(1).skip_while(|l| !l.starts_with("    menu item ")).take_while(|l| l.starts_with("    menu item ")).collect()
}

/// The columns of Details are Windows': their names, widths, and Size
/// alone right-aligned.
#[test]
fn details_has_windows_columns() {
    let kept: Vec<(String, u32, u32)> = WINDOWS
        .lines()
        .filter(|l| l.starts_with("    column "))
        .map(|l| (quoted(l, ": ").to_string(), word(l, "width ").parse().unwrap(), u32::from_str_radix(word(l, "fmt "), 16).unwrap() & 3))
        .collect();
    let ours: Vec<(String, u32, u32)> = COLUMNS.iter().map(|&(name, width, format)| (name.to_string(), width, format)).collect();
    assert_eq!(ours, kept);
    assert_eq!((size_text(0), size_text(1), size_text(1024), size_text(1025), size_text(3000)), ("0 KB".into(), "1 KB".into(), "1 KB".into(), "2 KB".into(), "3 KB".into()));
}

/// The views' menu is Windows' (ten items, Details marked, the two
/// switches greyed); each choice shows the list view's view Windows
/// showed, marks it, and has the switches as Windows had them; Auto
/// arrange and Align to grid turn LVS_AUTOARRANGE and LVS_EX_SNAPTOGRID;
/// a WM_COMMAND of a view's id does nothing; and the program's next
/// dialog comes up in the view chosen last.
#[test]
fn the_views_menu_is_windows_menu() {
    for (ptr, v6) in [(4, false), (8, false), (4, true), (8, true)] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        folders(&drive);
        let mut memory = Memory::new(ptr);
        let (hwnd, _heard, list) = dialog(&ctx, &mut memory, "C:\\fd2361\\a");
        let style_bits = || ctx.shared.borrow().gui.window(list_of(&ctx, hwnd)).unwrap().style & LVS_TYPEMASK;
        let first =menu_after("  the menu: 10 items");
        assert_eq!(first.len(), 10);
        assert_eq!(menu_items(&ctx, hwnd).len(), 10);
        assert_menu(&ctx, hwnd, &first, "at first");

        let chosen: Vec<&str> = WINDOWS.lines().take_while(|l| !l.starts_with("round v2")).filter(|l| l.starts_with("  menu item ") && l.contains(" chosen with ")).collect();
        assert_eq!(chosen.len(), 9);
        for line in chosen {
            let id: u32 = word(line, "(id ").trim_end_matches(')').parse().unwrap();
            let index = word(line, "menu item ");
            list.sent.borrow_mut().clear();
            assert!(choose(&ctx, &mut memory, hwnd, id), "{line}");
            let after = WINDOWS.lines().find(|l| l.starts_with(&format!("  after item {index}: list view style "))).unwrap();
            let view: u32 = word(after, "LVM_GETVIEW ").trim_end_matches(',').parse().unwrap();
            let style = u32::from_str_radix(word(after, "list view style "), 16).unwrap();
            let extended = u32::from_str_radix(word(after, "extended style "), 16).unwrap();
            let (shown_view, auto_arrange, align_to_grid) = shown(&ctx, hwnd);
            assert_eq!(VIEWS.iter().find(|v| v.0 == shown_view).unwrap().2, view, "ptr {ptr}: {line}");
            assert_eq!((auto_arrange, align_to_grid), (style & LVS_AUTOARRANGE != 0, extended & LVS_EX_SNAPTOGRID != 0), "ptr {ptr}: {line}");
            assert_menu(&ctx, hwnd, &menu_after(after), line);
            // What the list view is sent: the view, or the switch; and
            // in version 5, which answers the view 0, the style's view
            // bits (tiles: large icons) with a WM_STYLECHANGED.
            let sent: Vec<(u32, u32, u32)> = list.sent.borrow().iter().copied().filter(|m| matches!(m.0, LVM_SETVIEW | LVM_SETEXTENDEDLISTVIEWSTYLE)).collect();
            let expected = match id {
                AUTO_ARRANGE => vec![],
                ALIGN_TO_GRID => vec![(LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_SNAPTOGRID, LVS_EX_SNAPTOGRID)],
                _ => vec![(LVM_SETVIEW, view, 0)],
            };
            assert_eq!(sent, expected, "ptr {ptr}: {line}");
            let restyled = list.sent.borrow().iter().any(|m| (m.0, m.1) == (user::WM_STYLECHANGED, -16i32 as u32));
            assert_eq!(restyled, id == AUTO_ARRANGE || !v6 && id != ALIGN_TO_GRID, "ptr {ptr}, version 6 {v6}: {line}");
            if !v6 {
                assert_eq!(style_bits(), if view == 4 { 0 } else { view }, "ptr {ptr}: {line}");
            }
            assert!(ctx.shared.borrow().gui.window(list_of(&ctx, hwnd)).unwrap().visible, "ptr {ptr}, version 6 {v6}: {line}");
        }
        let style = ctx.shared.borrow().gui.window(list_of(&ctx, hwnd)).unwrap().style;
        assert_eq!(style & LVS_AUTOARRANGE, 0, "Auto arrange off: no LVS_AUTOARRANGE");

        // (WM_COMMAND 30986 and 30981 to the dialog: the view stays.)
        let before = shown(&ctx, hwnd);
        for line in WINDOWS.lines().filter(|l| l.starts_with("  WM_COMMAND ") && l.contains(" to the dialog: list view style ")) {
            super::super::command(&ctx, &mut memory, hwnd, word(line, "WM_COMMAND ").parse().unwrap(), 0);
            assert_eq!(shown(&ctx, hwnd), before, "{line}");
            assert_eq!(word(line, "LVM_GETVIEW "), "4", "{line}");
        }
        // A greyed item and one that is not the menu's are not chosen.
        assert!(choose(&ctx, &mut memory, hwnd, DETAILS));
        assert!(!choose(&ctx, &mut memory, hwnd, AUTO_ARRANGE) && !choose(&ctx, &mut memory, hwnd, 1) && !choose(&ctx, &mut memory, hwnd, u32::MAX));
        assert!(choose(&ctx, &mut memory, hwnd, 30980));
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);

        // Round v2: the next dialog of the program, in Tiles, the two
        // switches as a dialog has them at first.
        let (again, _heard, _list) = dialog(&ctx, &mut memory, "C:\\fd2361\\a");
        assert_eq!(shown(&ctx, again), (30980, true, false));
        assert_menu(&ctx, again, &menu_after("round v2"), "the next dialog");
        finish(&ctx, again);
        user::destroy_window(&ctx, &mut memory, again);
    }
}

/// The index of the dialog's entry `name`.
pub(super) fn entry(ctx: &ApiContext, hwnd: u32, name: &str) -> u32 {
    with_state(ctx, hwnd, |s| s.entries.iter().position(|e| e.0 == name)).flatten().unwrap_or_else(|| panic!("no entry {name}")) as u32
}

/// Write a notification of the list view's: the NMHDR and, after it,
/// `fields` of `layout` whole.
pub(super) fn note(memory: &mut Memory, list: u32, code: u32, layout: &crate::win32::x64::Layout, fields: &[(usize, u32)]) {
    let size = layout.size(memory.ptr == 8) + 3 * memory.ptr;
    memory.write_bytes(NOTE, &vec![0; size as usize + 64]).unwrap();
    // (An NMLVDISPINFO's LVITEM is after the header; an NMLISTVIEW's
    // layout holds its header.)
    let label = matches!(code, LVN_BEGINLABELEDITW | LVN_ENDLABELEDITW);
    let at = if label { NOTE + 3 * memory.ptr } else { NOTE };
    let view = View::new(memory, layout, at);
    for &(field, value) in fields {
        view.set(memory, field, value);
    }
    let header = View::new(memory, &crate::win32::x64::NMHDR, NOTE);
    header.set(memory, 0, list);
    header.set(memory, 1, VIEW_ID);
    header.set(memory, 2, code);
}

/// What the user does in the list view reaches the dialog: an item
/// selected is the file in File name and the hook's CDN_SELCHANGE; a
/// double click (or Enter) on a folder shows it; what the dialog itself
/// selects in the list is not told again.
#[test]
fn the_list_views_selection_is_the_dialogs() {
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        folders(&drive);
        let mut memory = Memory::new(ptr);
        let (hwnd, heard, list) = dialog(&ctx, &mut memory, "C:\\fd2361\\a");
        let view = list_of(&ctx, hwnd);
        // lst1 is there, hidden, under the view (as on Windows).
        let lst1 = controls::dialog_item_of(&ctx, hwnd, FILE_LIST_ID);
        let place = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| (w.visible, w.id, (w.x, w.y, w.width, w.height))).unwrap();
        assert_eq!(place(lst1), (false, FILE_LIST_ID, (99, 36, 450, 283)));
        assert_eq!(place(view), (true, VIEW_ID, (99, 36, 450, 283)));

        let one = entry(&ctx, hwnd, "one.txt");
        list.selected.set(one as i32);
        heard.borrow_mut().clear();
        note(&mut memory, view, LVN_ITEMCHANGED, &crate::win32::x64::NMLISTVIEW, &[(4, one), (6, LVIS_SELECTED | LVIS_FOCUSED), (7, 0), (8, LVIF_STATE)]);
        assert_eq!(notified(&ctx, &mut memory, hwnd, u64::from(NOTE)), Some(0));
        assert_eq!(file_name(&ctx, hwnd), "one.txt", "ptr {ptr}");
        assert_eq!(*heard.borrow(), [CDN_SELCHANGE as i32], "ptr {ptr}");
        // (A change that is not of the selection says nothing.)
        note(&mut memory, view, LVN_ITEMCHANGED, &crate::win32::x64::NMLISTVIEW, &[(4, one), (6, LVIS_SELECTED | LVIS_FOCUSED), (7, LVIS_SELECTED), (8, LVIF_STATE)]);
        assert_eq!(notified(&ctx, &mut memory, hwnd, u64::from(NOTE)), Some(0));
        assert_eq!(heard.borrow().len(), 1, "ptr {ptr}");

        // A double click on no item: nothing; on "deep": the folder.
        let deep = entry(&ctx, hwnd, "deep");
        list.selected.set(deep as i32);
        note(&mut memory, view, LVN_ITEMCHANGED, &crate::win32::x64::NMLISTVIEW, &[(4, deep), (6, LVIS_SELECTED), (7, 0), (8, LVIF_STATE)]);
        notified(&ctx, &mut memory, hwnd, u64::from(NOTE));
        note(&mut memory, view, NM_DBLCLK, &crate::win32::x64::NMLISTVIEW, &[(4, u32::MAX)]);
        assert_eq!(notified(&ctx, &mut memory, hwnd, u64::from(NOTE)), Some(0));
        assert_eq!(folder(&ctx, hwnd).unwrap(), "C:\\fd2361\\a", "ptr {ptr}");
        note(&mut memory, view, NM_DBLCLK, &crate::win32::x64::NMLISTVIEW, &[(4, deep)]);
        assert_eq!(notified(&ctx, &mut memory, hwnd, u64::from(NOTE)), Some(0));
        assert_eq!(folder(&ctx, hwnd).unwrap(), "C:\\fd2361\\a\\deep", "ptr {ptr}");

        // Up: "deep" is selected in the list above (its item's state set
        // by the dialog), and the hook hears CDN_FOLDERCHANGE, then
        // CDN_SELCHANGE once, not again for the list's own word of it.
        heard.borrow_mut().clear();
        list.sent.borrow_mut().clear();
        super::super::command(&ctx, &mut memory, hwnd, bars::UP, 0);
        assert_eq!(*heard.borrow(), [CDN_FOLDERCHANGE as i32, CDN_SELCHANGE as i32], "ptr {ptr}");
        let deep = entry(&ctx, hwnd, "deep");
        assert_eq!(ctx.shared.borrow().gui.window(lst1).unwrap().control.selected, deep as i32);
        let states: Vec<u32> = list.sent.borrow().iter().filter(|m| m.0 == LVM_SETITEMSTATE).map(|m| m.1).collect();
        assert_eq!(states, [u32::MAX, deep], "ptr {ptr}: all unselected, then the folder left selected");
        assert!(list.sent.borrow().contains(&(LVM_ENSUREVISIBLE, deep, 0)));
        // A notification that is not the dialog's list's is not taken.
        note(&mut memory, lst1, NM_DBLCLK, &crate::win32::x64::NMLISTVIEW, &[(4, deep)]);
        assert_eq!(notified(&ctx, &mut memory, hwnd, u64::from(NOTE)), None);
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}

/// New Folder, as round n1: the folder is made and selected, the hook
/// hears CDN_SELCHANGE, and its name is typed in the list
/// (LVM_EDITLABEL). The name typed renames the folder, which stays
/// selected; a name given up keeps it; the next is "New folder (2)". A
/// name that is there already is not taken (Windows asks there).
#[test]
fn a_new_folder_is_named_in_the_list() {
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        folders(&drive);
        let mut memory = Memory::new(ptr);
        let (hwnd, heard, list) = dialog(&ctx, &mut memory, "C:\\fd2361\\new");
        let view = list_of(&ctx, hwnd);
        let lst1 = controls::dialog_item_of(&ctx, hwnd, FILE_LIST_ID);
        let selected = |ctx: &ApiContext| ctx.shared.borrow().gui.window(lst1).unwrap().control.selected as u32;
        let hears: Vec<i32> = WINDOWS.lines().skip_while(|l| !l.starts_with("group newdir")).skip_while(|l| !l.contains("(New Folder, 1)")).skip(1).take_while(|l| l.contains("the hook: ")).map(|l| word(l, "code ").parse().unwrap()).collect();
        assert_eq!(hears, [CDN_SELCHANGE as i32]);
        let press = |ctx: &ApiContext, memory: &mut Memory, name: &str| {
            heard.borrow_mut().clear();
            list.sent.borrow_mut().clear();
            super::super::command(ctx, memory, hwnd, bars::NEW_FOLDER, 0);
            assert!(drive.join("fd2361/new").join(name).is_dir(), "ptr {ptr}: {name}");
            let index = entry(ctx, hwnd, name);
            assert_eq!(selected(ctx), index, "ptr {ptr}: {name} is selected");
            assert_eq!(*heard.borrow(), hears, "ptr {ptr}: {name}");
            assert_eq!(list.sent.borrow().last(), Some(&(LVM_EDITLABELW, index, 0)), "ptr {ptr}: {name} is being named");
            index
        };
        // The name typed (pszText) or given up (none).
        let typed = |memory: &mut Memory, index: u32, text: Option<&str>| {
            let units: Vec<u8> = text.unwrap_or_default().encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            memory.write_bytes(TEXT, &units).unwrap();
            note(memory, view, LVN_ENDLABELEDITW, &crate::win32::x64::LVITEM, &[(1, index), (5, if text.is_some() { TEXT } else { 0 })]);
            notified(&ctx, memory, hwnd, u64::from(NOTE))
        };

        let index = press(&ctx, &mut memory, "New folder");
        note(&mut memory, view, LVN_BEGINLABELEDITW, &crate::win32::x64::LVITEM, &[(1, index)]);
        assert_eq!(notified(&ctx, &mut memory, hwnd, u64::from(NOTE)), Some(0), "the folder can be named");
        assert_eq!(typed(&mut memory, index, Some("mine")), Some(1), "ptr {ptr}: the name is taken");
        assert!(drive.join("fd2361/new/mine").is_dir() && !drive.join("fd2361/new/New folder").exists());
        assert_eq!(entry(&ctx, hwnd, "mine"), selected(&ctx));
        assert_eq!(folder(&ctx, hwnd).unwrap(), "C:\\fd2361\\new", "the dialog is still up, there");

        let index = press(&ctx, &mut memory, "New folder");
        assert_eq!(typed(&mut memory, index, None), Some(0), "ptr {ptr}: Escape");
        assert!(drive.join("fd2361/new/New folder").is_dir());

        let index = press(&ctx, &mut memory, "New folder (2)");
        // (A name that is there and a character no name has bring a box:
        // `filedlg_rename_tests`.)
        assert_eq!(typed(&mut memory, index, Some("  ")), Some(0), "ptr {ptr}: no name");
        for name in ["mine", "New folder", "New folder (2)"] {
            assert!(drive.join("fd2361/new").join(name).is_dir(), "ptr {ptr}: {name}");
        }
        // (No way up in the list, as Windows' has none: #2408.)
        assert_eq!(with_state(&ctx, hwnd, |s| s.entries.iter().position(|e| e.0 == "..")).flatten(), None);
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}

/// The toolbar's tooltips are Windows': the dialog answers
/// TTN_GETDISPINFO (W and A) by the button's command with the text in
/// szText; Home and Libraries have none.
#[test]
fn the_bars_buttons_have_windows_tooltips() {
    let kept: Vec<(u32, String)> = WINDOWS
        .lines()
        .filter(|l| l.contains("TTN_GETDISPINFOW to the dialog: "))
        .map(|l| (word(l, "(command ").trim_end_matches("):").parse().unwrap(), quoted(l, "to the dialog: ").to_string()))
        .collect();
    assert_eq!(kept.len(), 6);
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        folders(&drive);
        let mut memory = Memory::new(ptr);
        let (hwnd, _heard, _list) = dialog(&ctx, &mut memory, "C:\\fd2361\\a");
        for (command, text) in &kept {
            for wide in [true, false] {
                memory.write_bytes(NOTE, &[0; 256]).unwrap();
                let header = View::new(&memory, &crate::win32::x64::NMHDR, NOTE);
                header.set(&mut memory, 1, *command);
                header.set(&mut memory, 2, if wide { TTN_GETDISPINFOW } else { TTN_GETDISPINFOA });
                let answer = notified(&ctx, &mut memory, hwnd, u64::from(NOTE));
                let at = memory.read_u32(NOTE + 3 * ptr).unwrap();
                if text.is_empty() {
                    assert_eq!((answer, at), (None, 0), "ptr {ptr}: {command}");
                } else {
                    assert_eq!((answer, at), (Some(0), NOTE + 4 * ptr), "ptr {ptr}: {command}: lpszText is szText");
                    assert_eq!(read_text_at(&mut memory, u64::from(at), wide), *text, "ptr {ptr}: {command}");
                }
            }
        }
        assert_eq!(tip(1), None);
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}
