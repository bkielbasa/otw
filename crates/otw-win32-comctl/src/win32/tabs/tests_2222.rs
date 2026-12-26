//! #2238: the tab control against what Windows printed of it
//! (`scripts/windows-oracle/tab2222.c`, run 51851142525, kept as
//! `testdata/tab2222-windows.txt`; Windows Server 2022 and 2025, x86 and
//! x64, comctl32 versions 5 and 6 printed these sections alike, so each
//! is replayed in both pointer sizes, themed and not): the rows of a
//! TCS_MULTILINE control as tabs come, are selected and go, in three sets
//! of labels and seven widths; a row of buttons scrolled; TCM_SETITEMSIZE
//! and what TCM_SETCURSEL, TCM_SETCURFOCUS and TCM_DELETEITEM leave
//! selected and focused; the notifications of keys and clicks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ORACLE: &str = include_str!("../testdata/tab2222-windows.txt");
const PARENT: u32 = 0x100;
const PARENT_PROC: u32 = 0x40_9000;
const TEXT: u32 = 0x7_0000;
const BLOCK: u32 = 0x7_1000;
const IMAGES: u32 = 0x00A1_0001;

/// The program: its memory and what its window was told, as `ctl2222.h`
/// prints it.
pub(super) struct Host {
    memory: crate::win32::nt6::testing::Sparse,
    pub(super) log: Vec<String>,
    /// What its window was told while the control was made, and every
    /// WM_DRAWITEM since (#2304).
    pub(super) made: Vec<String>,
}

impl GuestMemory for Host {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        assert_eq!(func, PARENT_PROC);
        // WM_NOTIFYFORMAT, NF_QUERY
        if (args[1], args[3]) == (0x0055, 3) {
            self.log.push("    WM_NOTIFYFORMAT from <SysTabControl32> NF_QUERY".to_string());
        }
        // WM_DRAWITEM, as `ctl2222.h` prints it.
        if args[1] == 0x002B {
            let item = View::new(&self.memory, &crate::win32::x64::DRAWITEMSTRUCT, args[3]);
            let field = |host: &mut Self, index: usize| item.get32(host, index);
            let rc = gdi::read_rect(self, item.at(7)).unwrap();
            let line = format!(
                "    WM_DRAWITEM wParam {} type {} action {} state {} id {} item {} from tab rc {} {} {} {} data {}",
                args[2],
                field(self, 0),
                field(self, 3),
                field(self, 4),
                field(self, 1),
                field(self, 2),
                rc.left,
                rc.top,
                rc.right,
                rc.bottom,
                item.get(self, 8)
            );
            self.made.push(line);
        }
        if args[1] != WM_NOTIFY {
            return Some(0);
        }
        let code = View::new(&self.memory, &crate::win32::x64::NMHDR, args[3]).get32(self, 2) as i32;
        let name = match code {
            -550 => "TCN_KEYDOWN",
            -551 => "TCN_SELCHANGE",
            -552 => "TCN_SELCHANGING",
            -554 => "TCN_FOCUSCHANGE",
            -2 => "NM_CLICK",
            -5 => "NM_RCLICK",
            -16 => "NM_RELEASEDCAPTURE",
            _ => return Some(0),
        };
        self.log.push(format!("    notify tab {name}"));
        Some(0)
    }
}

pub(super) fn control(ptr_size: u32, themed: bool, style: u32, size: (i32, i32)) -> (ApiContext, Host, u32) {
    const PROCS: [(u32, &str); 2] = [(0x7000_0300, "OTW_TabProc"), (0x7000_0304, "OTW_UpDownProc")];
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, x: 100, y: 100, width: 700, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = PARENT;
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(IMAGES, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
    let mut host = Host { memory: crate::win32::nt6::testing::Sparse::new(ptr_size), log: Vec::new(), made: Vec::new() };
    let params = user::CreateParams { class: "SysTabControl32".into(), style, parent: PARENT, x: 10, y: 10, width: size.0, height: size.1, menu: 500, ..Default::default() };
    let tabs = user::create_window(&ctx, &mut host, params);
    assert_ne!(tabs, 0);
    host.made = core::mem::take(&mut host.log);
    (ctx, host, tabs)
}

/// TCM_INSERTITEMA of a tab labelled `text` at `at`, with image `image`
/// when the control has images.
pub(super) fn insert(ctx: &ApiContext, host: &mut Host, tabs: u32, at: u32, text: &str, image: Option<i32>) {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    let _ = host.write_bytes(TEXT, &bytes);
    let view = View::new(host, &TCITEM, BLOCK);
    view.set(host, 0, TCIF_TEXT | if image.is_some() { TCIF_IMAGE } else { 0 });
    view.set(host, 3, TEXT);
    view.set(host, 5, image.unwrap_or(0) as u32);
    assert_eq!(user::send(ctx, host, tabs, 0x1307, at, BLOCK), at);
}

/// tab2222's `rows_line`.
pub(super) fn rows_line(ctx: &ApiContext, host: &mut Host, tabs: u32, what: &str) -> String {
    use core::fmt::Write;
    let answer = |host: &mut Host, msg: u32| user::send(ctx, host, tabs, msg, 0, 0) as i32;
    let count = answer(host, 0x1304);
    let mut line = format!("    {what}: count {count} current {} focus {} rows {}:", answer(host, 0x130B), answer(host, 0x132F), answer(host, 0x132C));
    for index in 0..count as u32 {
        let _ = gdi::write_rect(host, BLOCK, Rect::new(0, 0, 0, 0));
        user::send(ctx, host, tabs, 0x130A, index, BLOCK);
        let r = gdi::read_rect(host, BLOCK).unwrap();
        let _ = write!(line, " {},{},{},{}", r.left, r.top, r.right, r.bottom);
    }
    let (cw, ch) = ctx.shared.borrow().gui.window(tabs).map(user::client_size).unwrap();
    let _ = gdi::write_rect(host, BLOCK, Rect::new(0, 0, cw, ch));
    user::send(ctx, host, tabs, 0x1328, 0, BLOCK);
    let r = gdi::read_rect(host, BLOCK).unwrap();
    let _ = write!(line, " display {},{},{},{}", r.left, r.top, r.right, r.bottom);
    line
}

/// tab2222's `children`.
fn children(ctx: &ApiContext, tabs: u32) -> Vec<String> {
    let shared = ctx.shared.borrow();
    let mut lines = vec!["    children:".to_string()];
    for w in shared.gui.windows.iter().filter(|w| w.parent == tabs) {
        lines.push(format!("    child {} id {} at {},{},{},{} visible {}", w.class, w.id, w.x, w.y, w.x + w.width, w.y + w.height, u8::from(w.visible)));
    }
    lines
}

/// The kept sections: each one's name and lines.
fn sections() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut all: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in ORACLE.lines().skip(1) {
        match line.strip_suffix(':').filter(|_| !line.starts_with(' ')) {
            Some(name) => all.push((name, Vec::new())),
            None => all.last_mut().expect("a section").1.push(line),
        }
    }
    all
}

/// The style of a section's control, from its "create tab" line.
fn style_of(lines: &[&str]) -> u32 {
    let create = lines.iter().find(|l| l.contains("create tab SysTabControl32 style ")).expect("a create line");
    u32::from_str_radix(create.split(" style ").nth(1).unwrap().split(' ').next().unwrap(), 16).unwrap()
}

const NAMES: [[&str; 12]; 3] = [
    ["One", "Second tab", "Three", "A much longer fourth", "5", "Sixth", "Seven of them", "Eight", "Ninth tab here", "Ten", "Eleven", "Twelve tabs"],
    ["Alpha", "Be", "A considerably longer label", "Delta four", "E", "Foxtrot", "Golf course", "Hotel California", "India", "Juliet and Romeo", "Kilo", "Lima beans"],
    ["Wide label one", "Wide label number two", "Three", "Wide label four", "Five", "Six", "Wide label seven", "Eight", "Nine", "Wide label ten", "Eleven", "Twelve"],
];

/// What OTW's control prints where tab2222's `grown` printed `lines`:
/// the lines that differ, as "section / step".
fn grown(name: &str, lines: &[&str], ptr_size: u32, themed: bool) -> Vec<String> {
    let width = name.split(' ').zip(name.split(' ').skip(1)).find(|(_, next)| *next == "wide").map_or(300, |(n, _)| n.parse().unwrap());
    let names = &NAMES[if name.starts_with("grown b ") { 1 } else if name.starts_with("grown c ") { 2 } else { 0 }];
    let images = name.contains("images");
    let (ctx, mut host, tabs) = control(ptr_size, themed, style_of(lines), (width, 150));
    if images {
        user::send(&ctx, &mut host, tabs, 0x1303, 0, IMAGES);
    }
    let mut differ = Vec::new();
    for line in lines {
        let Some((what, _)) = line.trim_start().split_once(": count ") else { continue };
        let number = || what.rsplit(' ').next().unwrap().parse::<u32>().unwrap();
        match what {
            "selected 0 again" => {
                user::send(&ctx, &mut host, tabs, 0x130C, 0, 0);
            }
            // SWP_NOMOVE | SWP_NOZORDER
            "100 wider" | "as before" => {
                let width = if what == "as before" { width } else { width + 100 };
                user::set_window_pos(&ctx, &mut host, tabs, 0, 0, 0, width, 150, 0x6);
            }
            _ if what.starts_with("inserted ") => {
                let at = number();
                let image = images.then(|| if at % 4 == 3 { -1 } else { at as i32 % 3 });
                insert(&ctx, &mut host, tabs, at, names[at as usize], image);
            }
            _ if what.starts_with("selected ") => {
                user::send(&ctx, &mut host, tabs, 0x130C, number(), 0);
            }
            _ if what.starts_with("deleted ") => assert_eq!(user::send(&ctx, &mut host, tabs, 0x1308, 0, 0), 1),
            _ => panic!("{name}: {what}"),
        }
        if rows_line(&ctx, &mut host, tabs, what) != *line {
            differ.push(format!("{name} / {what}"));
        }
    }
    differ
}

/// The rows of tabs, twelve put in one by one, each selected, the
/// control made wider and narrower again, and the tabs taken out from
/// the front: every rectangle, the row count and the display area, as
/// Windows printed them. One layout of the 1,300 is not OTW's (see
/// `rows`).
#[test]
fn rows_of_tabs_are_windows() {
    for (ptr_size, themed) in [(4, false), (8, false), (4, true), (8, true)] {
        let mut differ = Vec::new();
        let mut replayed = 0;
        for (name, lines) in sections().iter().filter(|(name, _)| name.starts_with("grown ")) {
            differ.extend(grown(name, lines, ptr_size, themed));
            replayed += 1;
        }
        assert_eq!(replayed, 27);
        // (Not OTW's: one row of buttons scrolled by TCM_SETCURSEL, which
        // Windows moves by the buttons' widths without the gaps between
        // them; and the one layout `rows` names.)
        let known: Vec<String> = (3..12).map(|tab| format!("grown buttons / selected {tab}")).chain(["grown multiline 400 wide / deleted 1".to_string()]).collect();
        assert_eq!(differ, known, "x{ptr_size} themed {themed}");
    }
}

/// tab2222's `scrolled` and `sizes` replayed line by line: what each
/// message answers, the notifications in their order, the rectangles,
/// the up-down.
fn replayed(name: &str, lines: &[&str], ptr_size: u32, themed: bool) -> Vec<String> {
    let size = if name.starts_with("scrolled") { (200, 100) } else { (300, 150) };
    let (ctx, mut host, tabs) = control(ptr_size, themed, style_of(lines), size);
    let number = |text: &str| match text.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).unwrap(),
        None => text.parse::<i32>().unwrap() as u32,
    };
    let mut out = Vec::new();
    for line in lines {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["create", ..] => {
                if name.starts_with("scrolled") {
                    for at in 0..6 {
                        insert(&ctx, &mut host, tabs, at, &format!("Tab {at}"), None);
                    }
                }
            }
            ["tab", message, wparam, lparam, "->", ..] => {
                let msg = match *message {
                    "TCM_SETCURFOCUS" => 0x1330,
                    "TCM_SETCURSEL" => 0x130C,
                    "TCM_DELETEITEM" => 0x1308,
                    "TCM_DELETEALLITEMS" => 0x1309,
                    "TCM_SETITEMSIZE" => 0x1329,
                    "TCM_SETMINTABWIDTH" => 0x1331,
                    other => panic!("{other}"),
                };
                let answer = user::send(&ctx, &mut host, tabs, msg, number(wparam), number(lparam)) as i32;
                out.append(&mut host.log);
                out.push(format!("  tab {message} {wparam} {lparam} -> {answer} le=0"));
                // (`sizes` puts its three tabs in after the fourth
                // TCM_SETITEMSIZE.)
                if *message == "TCM_SETITEMSIZE" && number(lparam) == 0 && user::send(&ctx, &mut host, tabs, 0x1304, 0, 0) == 0 {
                    for at in 0..3 {
                        insert(&ctx, &mut host, tabs, at, if at == 1 { "A longer one" } else { "Tab" }, None);
                    }
                }
            }
            ["tab", "key", vk] => {
                out.push(line.to_string());
                user::send(&ctx, &mut host, tabs, user::WM_KEYDOWN, number(vk), 0);
                user::send(&ctx, &mut host, tabs, 0x0101, number(vk), 0);
                out.append(&mut host.log);
            }
            ["tab", button @ ("left" | "right"), "click", x, y] => {
                out.push(line.to_string());
                let (down, up, keys) = if *button == "left" { (WM_LBUTTONDOWN, WM_LBUTTONUP, 1) } else { (0x0204, 0x0205, 2) };
                let at = (number(x) & 0xFFFF) | number(y) << 16;
                user::send(&ctx, &mut host, tabs, down, keys, at);
                user::send(&ctx, &mut host, tabs, up, 0, at);
                out.append(&mut host.log);
            }
            ["children:"] => out.extend(children(&ctx, tabs)),
            ["child", ..] | ["notify", ..] => {}
            _ if unanswered(line) => {}
            _ => {
                let (what, _) = line.trim_start().split_once(": count ").unwrap_or_else(|| panic!("{name}: {line}"));
                out.push(rows_line(&ctx, &mut host, tabs, what));
            }
        }
    }
    out
}

/// A line `replayed` has no answer for: the control made and destroyed,
/// the keyboard focus given, the font, WM_NOTIFYFORMAT (#2240).
fn unanswered(line: &str) -> bool {
    let line = line.trim_start();
    line == "focus tab" || line == "focus is tab" || ["create tab ", "destroy tab", "font '", "WM_NOTIFYFORMAT "].iter().any(|start| line.starts_with(start))
}

/// The lines of a section `replayed` answers for.
fn kept(lines: &[&'static str]) -> Vec<&'static str> {
    lines.iter().copied().filter(|l| !unanswered(l)).collect()
}

/// The lines of `ours` that are not Windows', each with Windows' line.
fn differences(ours: &[String], windows: &[&str]) -> Vec<String> {
    assert_eq!(ours.len(), windows.len(), "\n{}\n-- Windows --\n{}", ours.join("\n"), windows.join("\n"));
    ours.iter().zip(windows).filter(|(o, w)| o != w).map(|(o, w)| format!("{}\n  Windows: {}", o.trim_start(), w.trim_start())).collect()
}

/// TCM_SETITEMSIZE answers the size before (96 x 0 at first, in every
/// style), a height makes tabs and buttons that high and a width only
/// TCS_FIXEDWIDTH tabs that wide (0: none); TCM_SETMINTABWIDTH; a tab
/// there is not is not selected (-1) and -1 selects none; the focus
/// follows the selection but among buttons, where TCM_SETCURFOCUS tells
/// TCN_FOCUSCHANGE and selects nothing; what is left selected and
/// focused as tabs are deleted.
#[test]
fn item_sizes_selection_and_focus_are_windows() {
    for (ptr_size, themed) in [(4, false), (8, false), (4, true), (8, true)] {
        for (name, lines) in sections().iter().filter(|(name, _)| name.starts_with("sizes")) {
            let ours = replayed(name, lines, ptr_size, themed);
            assert_eq!(differences(&ours, &kept(lines)), Vec::<String>::new(), "{name} x{ptr_size} themed {themed}");
        }
    }
}

/// Six tabs or buttons in a control 200 wide: the up-down and where it
/// is, the tabs scrolled to the one selected or focused, the keys (the
/// parent told TCN_KEYDOWN first; the arrows, Home and End select a tab
/// but only move the focus among buttons, where Space selects), clicks
/// (a tab selected as the button goes down and NM_CLICK as it comes up;
/// a button selected as it comes up, after NM_CLICK and before
/// NM_RELEASEDCAPTURE), NM_RCLICK, and tabs deleted. Not Windows':
/// buttons scrolled by TCM_SETCURSEL while the focus is elsewhere are
/// one gap further right on Windows.
#[test]
fn a_scrolled_row_of_tabs_or_buttons_is_windows() {
    for (ptr_size, themed) in [(4, false), (8, false), (4, true), (8, true)] {
        for (name, lines) in sections().iter().filter(|(name, _)| name.starts_with("scrolled")) {
            let ours = replayed(name, lines, ptr_size, themed);
            let differ: Vec<String> = differences(&ours, &kept(lines)).iter().map(|d| d.split(": count").next().unwrap().to_string()).collect();
            let known: &[&str] = if *name == "scrolled tabs" { &[] } else { &["selected 5"] };
            assert_eq!(differ, known, "{name} x{ptr_size} themed {themed}\n{}", differences(&ours, &kept(lines)).join("\n"));
        }
    }
}
