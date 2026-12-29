//! A popup's items the program draws (#2814), against Windows' answers to
//! `heidi2804.c`'s `menu` part (testdata/heidi2804-menu-windows.txt): each
//! kept menu is tracked by a 32-bit and a 64-bit program, the Down key
//! posted as the menu goes idle, and what its owner hears compared with
//! the kept lines, the clip box and the size of a menu with text of its
//! own left out (OTW draws that in its own font).

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMenu, GuestWindow, MenuItem};

const KEPT: &str = include_str!("testdata/heidi2804-menu-windows.txt");
const OWNER: u32 = 0x10;
const MENU: u32 = 0x500;
const SUB: u32 = 0x501;
const PROC: u32 = 0x7000_0000;

/// The kept lines under `title`.
fn kept(title: &str) -> Vec<String> {
    let mut lines = KEPT.lines().skip_while(|line| *line != title);
    assert!(lines.next().is_some(), "{title}");
    lines.take_while(|line| line.starts_with("  ")).map(without_clip).collect()
}

/// A line without the DC's clip box.
fn without_clip(line: &str) -> String {
    match (line.find(" clip "), line.find(" font ")) {
        (Some(from), Some(to)) => format!("{}{}", &line[..from], &line[to..]),
        _ => line.to_owned(),
    }
}

struct Program<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    lines: Vec<String>,
    /// What WM_MEASUREITEM is answered; None: left alone.
    size: Option<(i32, i32)>,
    downs: u32,
}

impl Program<'_> {
    fn track(&mut self) -> Vec<String> {
        self.lines.clear();
        let ctx = self.ctx;
        track_popup(ctx, self, MENU, 0, 100, 100, OWNER);
        core::mem::take(&mut self.lines)
    }

    fn drawn(&mut self, wparam: u32, lparam: u32) {
        let view = View::new(&self.memory, &DRAWITEMSTRUCT, lparam);
        let [kind, ctl, item, action, state, menu, hdc] = [0, 1, 2, 3, 4, 5, 6].map(|field| view.get32(&mut self.memory, field));
        let rect = crate::win32::gdi::read_rect_at(&mut self.memory, view.at_whole(7)).unwrap();
        let data = view.get(&mut self.memory, 8);
        assert_eq!(menu, MENU, "hwndItem");
        let shared = self.ctx.shared.borrow();
        let attrs = &shared.gdi.dcs[&hdc].attrs;
        let face = shared.gdi.font(attrs.font);
        self.lines.push(format!(
            "  WM_DRAWITEM w {wparam:x} type {kind} ctl {ctl} item {item:x} action {action} state {state:x} hwnd menu rect {},{}-{},{} data {data:x} text {:06x} on {:06x} mode {} font {} {} dcwindow 1",
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            attrs.text_color,
            attrs.bk_color,
            attrs.bk_mode,
            face.height,
            String::from_utf8_lossy(&face.face)
        ));
    }
}

impl GuestMemory for Program<'_> {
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
    fn call_guest(&mut self, _func: u32, args: &[u32]) -> Option<u32> {
        let (msg, wparam, lparam) = (args[1], args[2], args[3]);
        match msg {
            WM_MEASUREITEM => {
                let view = View::new(&self.memory, &MEASUREITEMSTRUCT, lparam);
                let [kind, ctl, item, width, height] = [0, 1, 2, 3, 4].map(|field| view.get32(&mut self.memory, field));
                let data = view.get(&mut self.memory, 5);
                self.lines.push(format!("  WM_MEASUREITEM w {wparam:x} type {kind} ctl {ctl} item {item:x} size {width}x{height} data {data:x}"));
                if let Some((width, height)) = self.size {
                    view.set(&mut self.memory, 3, width as u32);
                    view.set(&mut self.memory, 4, height as u32 + (item & 3));
                }
            }
            WM_DRAWITEM => self.drawn(wparam, lparam),
            WM_MENUSELECT if wparam >> 16 != 0xFFFF => self.lines.push(format!("  WM_MENUSELECT {:x} {:x}", wparam & 0xFFFF, wparam >> 16)),
            // WM_ENTERIDLE.
            0x0121 if self.downs > 0 => {
                if self.lines.iter().all(|line| !line.contains("popup window")) {
                    let shared = self.ctx.shared.borrow();
                    let popup = shared.gui.windows.iter().find(|w| w.class == "#32768").unwrap();
                    let (width, height) = user::client_size(popup);
                    let line = format!("  popup window {}x{} client {width}x{height} style 94800000 ex 189", popup.width, popup.height);
                    drop(shared);
                    self.lines.push(line);
                }
                self.downs -= 1;
                user::post(self.ctx, OWNER, 0x0100, 0x28, 0);
            }
            _ => {}
        }
        Some(0)
    }
}

/// The program's window and its menu of `items`.
fn context(ptr: u32, items: Vec<MenuItem>) -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr == 8;
        shared.gui.menus.insert(MENU, GuestMenu { items, popup: true });
        shared.gui.menus.insert(SUB, GuestMenu { items: vec![MenuItem { id: 20, text: vec![b'I'.into()], ..Default::default() }], popup: true });
        shared.gui.windows.push(GuestWindow { hwnd: OWNER, class: "Owner".into(), width: 400, height: 300, style: WS_POPUP, wndproc: PROC, visible: true, ..Default::default() });
    }
    ctx
}

fn program(ctx: &ApiContext, ptr: u32, size: Option<(i32, i32)>, downs: u32) -> Program<'_> {
    Program { ctx, memory: Sparse::new(ptr), lines: Vec::new(), size, downs }
}

fn own(id: u32, flags: u32, data: u64) -> MenuItem {
    MenuItem { id, flags: MF_OWNERDRAW | flags, data, ..Default::default() }
}

fn all_owner_drawn() -> Vec<MenuItem> {
    vec![
        own(10, 0, 0x111),
        own(11, MF_CHECKED, 0x222),
        own(12, MF_SEPARATOR, 0x333),
        own(13, MF_GRAYED | MF_DISABLED, 0x444),
        MenuItem { submenu: SUB, ..own(14, MFS_DEFAULT | MF_POPUP, 0x555) },
    ]
}

/// HeidiSQL's More menu was an empty dark block: its items are the
/// program's to draw, and it was never asked to.
#[test]
fn an_owner_drawn_popup_is_measured_once_and_drawn_by_its_owner() {
    for ptr in [4, 8] {
        let ctx = context(ptr, all_owner_drawn());
        let mut program = program(&ctx, ptr, Some((90, 24)), 2);
        assert_eq!(program.track(), kept("all owner-drawn"), "{ptr}");
        // (Opened again: drawn at once, not measured.)
        assert_eq!(program.track(), kept("all owner-drawn again"), "{ptr}");
    }
}

#[test]
fn an_item_its_owner_does_not_measure_is_the_check_marks_room() {
    for ptr in [4, 8] {
        let ctx = context(ptr, vec![own(10, 0, 0x111), own(11, 0, 0x222)]);
        let mut program = program(&ctx, ptr, None, 1);
        let lines = program.track();
        let kept = kept("not measured");
        assert_eq!(lines[..kept.len()], kept, "{ptr}");
    }
}

/// HBMMENU_CALLBACK: the owner draws the bitmap, OTW the rest.
#[test]
fn a_callback_bitmap_is_drawn_in_its_place_in_the_row() {
    for (ptr, callback) in [(4, 0xFFFF_FFFF), (8, u64::MAX)] {
        let item = |id: u32, flags: u32, bitmap: u64, data: u64| MenuItem { id, flags, bitmap, data, text: "Item".encode_utf16().collect(), ..Default::default() };
        let ctx = context(ptr, vec![item(10, 0, callback, 0x111), item(11, MF_CHECKED, callback, 0x222), item(12, 0, 0, 0x333)]);
        let mut program = program(&ctx, ptr, Some((24, 24)), 2);
        let mut lines = program.track();
        lines.retain(|line| !line.contains("popup window"));
        assert_eq!(lines, kept("callback bitmaps"), "{ptr}");
    }
}

/// Another type, text or bitmap: the owner is asked again. A state alone:
/// not.
#[test]
fn an_item_changed_is_measured_again() {
    use crate::win32::x64::MENUITEMINFO;
    const INFO: u32 = 0x2_0000;
    for ptr in [4, 8] {
        let ctx = context(ptr, vec![own(10, 0, 0x111)]);
        let mut program = program(&ctx, ptr, Some((90, 24)), 0);
        program.track();
        let set = |program: &mut Program<'_>, mask: u32, kind: u32| {
            let view = View::new(&program.memory, &MENUITEMINFO, INFO);
            view.set(&mut program.memory, 0, MENUITEMINFO.size(ptr == 8));
            view.set(&mut program.memory, 1, mask);
            view.set(&mut program.memory, 2, kind);
            view.set(&mut program.memory, 3, 0);
            assert_eq!(iteminfo::set_menu_item_info(&ctx, program, &[MENU, 0, 1, INFO], true), 1);
            program.track().iter().filter(|line| line.contains("WM_MEASUREITEM")).count()
        };
        // MIIM_STATE, MIIM_FTYPE.
        assert_eq!(set(&mut program, 0x1, 0), 0, "{ptr}: a state");
        assert_eq!(set(&mut program, 0x100, MF_OWNERDRAW), 1, "{ptr}: its type");
    }
}

/// Such a popup is light on the dark look.
#[test]
fn a_popup_with_owner_drawn_items_is_the_classic_light_one() {
    let menu = GuestMenu { items: vec![own(10, 0, 0), MenuItem { id: 11, text: "Quit".encode_utf16().collect(), ..Default::default() }], popup: true };
    let ctx = ApiContext::default();
    let shared = ctx.shared.borrow();
    let (lines, layout) = (popup_lines(&shared, &menu), popup_layout(&shared, &menu));
    let mut surface = crate::win32::gfx::Surface::new(layout.width, layout.height, 24);
    let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
    draw_popup(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() }, &menu, &lines, &layout, 1);
    let at = |row: Rect| surface.get(row.left + 1, row.top + 1);
    assert_eq!(at(layout.rows[0]), Some(sys_color(GROUND)), "the program's row, left to it");
    assert_eq!(at(layout.rows[1]), Some(sys_color(HOT)), "the menu's own, selected");
}
