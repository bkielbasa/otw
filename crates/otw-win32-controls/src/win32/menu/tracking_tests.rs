//! Tests of the menu loop, the bar's and the popups' layout and MENUBARINFO.

use super::*;
use crate::win32::user::CAPTION_HEIGHT;
use crate::win32::{ApiContext, GuestMenu, MenuItem};

fn text(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// A popup menu 0x500 (One, a submenu 0x501, Three) open in a window
/// at 300,200 (mirrored with `rtl`), its second item selected.
fn with_popup(rtl: bool) -> (ApiContext, i32, i32) {
    let ctx = ApiContext::default();
    let (width, height) = {
        let mut shared = ctx.shared.borrow_mut();
        let items = vec![
            MenuItem { id: 601, text: text("One"), ..Default::default() },
            MenuItem { flags: MF_POPUP, text: text("Two"), submenu: 0x501, ..Default::default() },
            MenuItem { id: 603, text: text("Three"), ..Default::default() },
        ];
        shared.gui.menus.insert(0x500, GuestMenu { items, popup: true });
        let layout = popup_layout(&shared, &shared.gui.menus[&0x500].clone());
        let ex_style = if rtl { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
        shared.gui.windows.push(GuestWindow { hwnd: 0x90, class: "#32768".into(), x: 300, y: 200, width: layout.width, height: layout.height, style: WS_POPUP, ex_style, visible: true, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Owner".into(), width: 400, height: 300, visible: true, ..Default::default() });
        shared.gui.open_menus = vec![(0x500, 0x90, 1)];
        shared.gui.menu_tracking = true;
        (layout.width, layout.height)
    };
    (ctx, width, height)
}

/// #844 (Windows Server 2022 and 2025, run 50324295889): an open
/// popup's items are told by GetMenuItemRect on the screen, with no
/// window or the owner alike (there 3,3 to 150,25 and so on of a
/// popup 153 wide with rows 22 high); a menu not open: it fails.
#[test]
fn get_menu_item_rect_tells_an_open_popups_items() {
    for rtl in [false, true] {
        let (ctx, width, _) = with_popup(rtl);
        let shared = ctx.shared.borrow();
        let first = item_rect(&shared, 0, 0x500, 0).unwrap();
        assert_eq!(first, Rect::new(303, 203, 300 + width - 3, 203 + ITEM_HEIGHT), "rtl {rtl}");
        assert_eq!(item_rect(&shared, 0x10, 0x500, 2).unwrap(), Rect::new(303, 203 + 2 * ITEM_HEIGHT, 300 + width - 3, 203 + 3 * ITEM_HEIGHT));
        assert_eq!(item_rect(&shared, 0, 0x500, 3), None, "past the last");
        assert_eq!(item_rect(&shared, 0, 0x501, 0), None, "a menu that is not open");
    }
}

/// #844: GetMenuBarInfo(the popup's window, OBJID_CLIENT, 0) is the
/// items' area, its menu, fBarFocused and fFocused; of an item (from
/// 1) its rectangle, fFocused for the one selected; past the last
/// it fails; OBJID_CLIENT of a window that is no menu fails with
/// ERROR_INVALID_MENU_HANDLE (1401).
#[test]
fn get_menu_bar_info_tells_a_popup() {
    const OBJID_CLIENT: u32 = 0xFFFF_FFFC;
    let (ctx, width, height) = with_popup(false);
    let shared = ctx.shared.borrow();
    let whole = bar_info(&shared, 0x90, OBJID_CLIENT, 0).unwrap();
    assert_eq!(whole, BarInfo { rect: Rect::new(303, 203, 300 + width - 3, 200 + height - 3), menu: 0x500, popup: 0, bar_focused: true, focused: true });
    let third = bar_info(&shared, 0x90, OBJID_CLIENT, 3).unwrap();
    assert_eq!((third.rect, third.focused), (item_rect(&shared, 0, 0x500, 2).unwrap(), false));
    assert!(bar_info(&shared, 0x90, OBJID_CLIENT, 2).unwrap().focused, "the item selected");
    assert_eq!(bar_info(&shared, 0x90, OBJID_CLIENT, 4), Err(0));
    assert_eq!(bar_info(&shared, 0x10, OBJID_CLIENT, 0), Err(1401));
    assert_eq!(bar_info(&shared, 0x10, 0xFFFF_FFFD, 0), Err(0), "a window with no menu bar");
}

/// MENUBARINFO in each layout: the handles at 20 and 24, or 8 bytes
/// each at 24 and 32, then the flags' two bits.
#[test]
fn menubarinfo_is_written_in_the_process_layout() {
    let info = BarInfo { rect: Rect::new(1, 2, 3, 4), menu: 0x500, popup: 0x90, bar_focused: true, focused: false };
    let mut narrow = crate::win32::nt6::testing::Sparse::new(4);
    write_bar_info(&mut narrow, 0x3000, &info);
    let word = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| crate::kernel::memory::GuestMemory::read_u32(m, 0x3000 + at).unwrap_or(0);
    assert_eq!([word(&mut narrow, 4), word(&mut narrow, 16), word(&mut narrow, 20), word(&mut narrow, 24), word(&mut narrow, 28)], [1, 4, 0x500, 0x90, 1]);
    let mut wide = crate::win32::nt6::testing::Sparse::new(8);
    write_bar_info(&mut wide, 0x3000, &info);
    assert_eq!([word(&mut wide, 16), word(&mut wide, 24), word(&mut wide, 32), word(&mut wide, 40)], [4, 0x500, 0x90, 1]);
}

/// MN_GETHMENU to a popup menu's window is its menu.
#[test]
fn mn_gethmenu_is_the_popups_menu() {
    let (ctx, ..) = with_popup(false);
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    assert_eq!(menu_proc(&ctx, &mut memory, 0x90, 0x01E1, 0, 0), 0x500);
    assert_eq!(menu_proc(&ctx, &mut memory, 0x10, 0x01E1, 0, 0), 0);
}

/// #845 (run 50324295889): a submenu opens over its popup's last
/// pixels, a mirrored popup's to its left; and a mirrored menu's
/// Left is the key that opens it.
#[test]
fn a_mirrored_popups_submenu_is_at_its_left_and_left_opens_it() {
    assert_eq!(submenu_left(false, 300, 153, 148), 447);
    assert_eq!(submenu_left(true, 147, 153, 148), 2, "147..300's submenu at 2..150");
    assert_eq!((forward_key(false), forward_key(true)), (0x27, 0x25));
}

/// The menu's owner: what it is told while the menu is up. At each
/// WM_ENTERIDLE(MSGF_MENU): the popups open and the last
/// WM_MENUSELECT's item and menu.
struct Owner<'a> {
    ctx: &'a ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
    selected: (u32, u32),
    idles: Vec<(Vec<u32>, (u32, u32))>,
    /// The last WM_MENUSELECT's flags, and at each idle those and
    /// the popup windows' left, right and top.
    flags: u32,
    seen: Vec<(u32, Vec<(i32, i32, i32)>)>,
    /// EndMenu at this idle.
    end_at: Option<usize>,
    /// The input to come, an event at each idle (as a person's:
    /// the menu is idle between them).
    pending: std::collections::VecDeque<RawInput>,
}

impl GuestMemory for Owner<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest(&mut self, _func: u32, args: &[u32]) -> Option<u32> {
        match args[1] {
            WM_MENUSELECT => {
                self.selected = (args[2] & 0xFFFF, args[3]);
                self.flags = args[2] >> 16;
            }
            user::WM_ENTERIDLE => {
                assert_eq!(args[2], crate::win32::inputhook::MSGF_MENU);
                let open = self.ctx.shared.borrow().gui.open_menus.iter().map(|m| m.0).collect();
                self.idles.push((open, self.selected));
                let places = self.ctx.shared.borrow().gui.windows.iter().filter(|w| w.class == "#32768").map(|w| (w.x, w.x + w.width, w.y)).collect();
                self.seen.push((self.flags, places));
                if let Some(event) = self.pending.pop_front() {
                    self.ctx.shared.borrow_mut().gui.push_input(event);
                }
                if self.end_at == Some(self.idles.len()) {
                    let ctx = self.ctx;
                    dispatch(ctx, self, "EndMenu", &[], 0);
                }
            }
            _ => {}
        }
        Some(0)
    }
}

/// The popup 0x500 (601, a submenu 0x501 of 611 and 612, 603)
/// tracked at 300,200 by an owner (mirrored with `rtl`) with these
/// keys pressed and let go; what the owner saw at each idle, the popup
/// windows left open and the input left.
fn tracked(rtl: bool, keys: &[u32], end_at: Option<usize>) -> (Vec<(Vec<u32>, (u32, u32))>, Vec<(i32, i32)>, usize) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        let item = |id: u32, label: &str| MenuItem { id, text: text(label), ..Default::default() };
        shared.gui.menus.insert(0x500, GuestMenu { items: vec![item(601, "One"), MenuItem { flags: MF_POPUP, text: text("Two"), submenu: 0x501, ..Default::default() }, item(603, "Three")], popup: true });
        shared.gui.menus.insert(0x501, GuestMenu { items: vec![item(611, "First"), item(612, "Second")], popup: true });
        let ex_style = if rtl { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Owner".into(), width: 400, height: 300, style: WS_POPUP, ex_style, wndproc: 0x7000_0000, visible: true, ..Default::default() });
    }
    let pending = keys.iter().flat_map(|&vk| [true, false].map(|down| RawInput::Key { vk, down, ch: None, origin: None, given: None })).collect();
    let mut owner = Owner { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), selected: (0, 0), idles: Vec::new(), flags: 0, seen: Vec::new(), end_at, pending };
    let spans = |ctx: &ApiContext| ctx.shared.borrow().gui.windows.iter().filter(|w| w.class == "#32768").map(|w| (w.x, w.x + w.width)).collect::<Vec<_>>();
    track_popup(&ctx, &mut owner, 0x500, 0x100, 300, 200, 0x10);
    let left = ctx.shared.borrow().gui.input.len() + owner.pending.len();
    (owner.idles, spans(&ctx), left)
}

/// #844, #845 (Windows Server 2022 and 2025, run 50324295889): Down
/// selects an item, on one with a submenu without opening it; Right
/// opens it with its first item selected; Left closes it; Enter
/// opens it; Escape closes it, and each time the item it came from
/// is the one selected again. WM_ENTERIDLE comes when the menu
/// opens and after each event taken: 13 times for six keys pressed
/// and let go.
#[test]
fn keys_walk_a_popup_and_its_submenu_and_the_owner_idles_after_each() {
    let (idles, _, left) = tracked(false, &[0x28, 0x28, 0x27, 0x25, 0x0D, 0x1B, 0x1B], None);
    assert_eq!(left, 1, "the last Escape's release is not the menu's");
    assert_eq!(idles.len(), 13);
    let after = |key: usize| idles[2 * key + 1].clone();
    assert_eq!(idles[0], (vec![0x500], (0, 0)), "opened");
    assert_eq!(after(0), (vec![0x500], (601, 0x500)), "Down");
    assert_eq!(after(1), (vec![0x500], (1, 0x500)), "Down: the submenu's item, not opened");
    assert_eq!(after(2), (vec![0x500, 0x501], (611, 0x501)), "Right");
    assert_eq!(after(3), (vec![0x500], (1, 0x500)), "Left");
    assert_eq!(after(4), (vec![0x500, 0x501], (611, 0x501)), "Enter");
    assert_eq!(after(5), (vec![0x500], (1, 0x500)), "Escape");
}

/// #845 (run 50324295889): in a mirrored window's menu Right does
/// nothing on the submenu's item and Left opens it, to the popup's
/// left; then Right closes it. EndMenu from WM_ENTERIDLE ends the
/// menu there.
#[test]
fn a_mirrored_menus_arrow_keys_are_turned_round() {
    let (idles, popups, left) = tracked(true, &[0x28, 0x28, 0x27, 0x25, 0x27, 0x28], Some(8));
    let after = |key: usize| idles[2 * key + 1].clone();
    assert_eq!(after(2), (vec![0x500], (1, 0x500)), "Right: nothing");
    assert_eq!(after(3), (vec![0x500, 0x501], (611, 0x501)), "Left opens it");
    assert_eq!(idles.len(), 8, "EndMenu at the eighth");
    assert_eq!(left, 5, "the rest of the keys were not the menu's");
    assert_eq!(popups, [], "closed");
    // Where the submenu opened: its right edge over the popup's
    // first 3 pixels.
    let (ctx, ..) = with_popup(true);
    let shared = ctx.shared.borrow();
    let parent = shared.gui.window(0x90).unwrap();
    let sub = popup_layout(&shared, &GuestMenu { items: vec![MenuItem { id: 1, text: text("First"), ..Default::default() }], popup: true }).width;
    assert_eq!(submenu_left(true, parent.x, parent.width, sub) + sub, parent.x + 3);
}

const BAR: u32 = 0x600;
const FILE: u32 = 0x601;
const RECENT: u32 = 0x602;
const EDIT: u32 = 0x603;
const VIEW: u32 = 0x604;

/// A framed window at 120,120, 300 x 200 (mirrored with `rtl`) with
/// a menu bar: File (701, a submenu Recent of 711), Edit (703), View
/// (704), as the MIRROR guest's.
fn framed(rtl: bool) -> ApiContext {
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    let item = |id: u32, label: &str| MenuItem { id, text: text(label), ..Default::default() };
    let sub = |label: &str, submenu: u32| MenuItem { flags: MF_POPUP, text: text(label), submenu, ..Default::default() };
    shared.gui.menus.insert(BAR, GuestMenu { items: vec![sub("&File", FILE), sub("&Edit", EDIT), sub("&View", VIEW)], popup: false });
    shared.gui.menus.insert(FILE, GuestMenu { items: vec![item(701, "Open"), sub("Recent", RECENT)], popup: true });
    shared.gui.menus.insert(RECENT, GuestMenu { items: vec![item(711, "One")], popup: true });
    shared.gui.menus.insert(EDIT, GuestMenu { items: vec![item(703, "Copy")], popup: true });
    shared.gui.menus.insert(VIEW, GuestMenu { items: vec![item(704, "Zoom")], popup: true });
    let ex_style = if rtl { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
    shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Frame".into(), x: 120, y: 120, width: 300, height: 200, style: 0x00CF_0000, ex_style, menu: BAR, wndproc: 0x7000_0000, visible: true, ..Default::default() });
    drop(shared);
    ctx
}

/// What the owner saw after each key: the menus open, the item
/// selected, its menu and the flags; and the popups' places then.
type Walk = Vec<(Vec<u32>, u32, u32, u32)>;

/// A walk's menu for the system menu's place in the bar.
const SYS_PLACE: u32 = 0xF1AC_E000;

/// The framed window's menu bar entered with SC_KEYMENU and `ch`
/// ('f': File opened; 0: the bar alone), then these keys. The first
/// entry is the menu as it opened. Also the system menu's handle.
fn bar_walk(rtl: bool, ch: u32, keys: &[u32]) -> (Walk, Vec<Vec<(i32, i32, i32)>>, u32) {
    walk_bar(framed(rtl), ch, keys)
}

/// The same of a window made already.
fn walk_bar(ctx: ApiContext, ch: u32, keys: &[u32]) -> (Walk, Vec<Vec<(i32, i32, i32)>>, u32) {
    let sys = sys_menu(&ctx, 0x10);
    let pending = keys.iter().flat_map(|&vk| [true, false].map(|down| RawInput::Key { vk, down, ch: None, origin: None, given: None })).collect();
    let mut owner = Owner { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), selected: (0, 0), idles: Vec::new(), flags: 0, seen: Vec::new(), end_at: Some(2 * keys.len() + 1), pending };
    key_menu(&ctx, &mut owner, 0x10, ch);
    // (The menu that stands for the system menu's place in the bar, as
    // `SYS_PLACE`, #1640.)
    let place = ctx.shared.borrow().gui.window(0x10).and_then(|w| w.props.iter().find(|(k, _)| k == "otw_sysplace").map(|(_, v)| *v));
    let named = |menu: u32| if Some(menu) == place { SYS_PLACE } else { menu };
    let at = |i: usize| (owner.idles[i].0.clone(), owner.idles[i].1 .0, named(owner.idles[i].1 .1), owner.seen[i].0);
    let walk = core::iter::once(0).chain((0..keys.len()).map(|key| 2 * key + 1)).map(at).collect();
    let places = core::iter::once(0).chain((0..keys.len()).map(|key| 2 * key + 1)).map(|i| owner.seen[i].1.clone()).collect();
    (walk, places, sys)
}

const RIGHT: u32 = 0x27;
const LEFT: u32 = 0x25;
const DOWN: u32 = 0x28;
/// SC_RESTORE, the system menu's first item: greyed in a restored
/// window, so WM_MENUSELECT's flags are MF_SYSMENU | MF_HILITE |
/// MF_GRAYED | MF_DISABLED.
const RESTORE: u32 = 61728;

/// #864 (Windows Server 2022 and 2025, run 50333635996, "File
/// opened (SC_KEYMENU, f); Right, Right, Right, Left" and "File
/// opened; Down (to Recent), Right, Right, Left, Left, Left"): the
/// system menu is in the menu bar's ring, after its last item and
/// before its first, and opens under the caption's icon with its
/// first item selected (61728, flags 2083).
#[test]
fn the_system_menu_is_in_the_menu_bars_ring() {
    let (walk, places, sys) = bar_walk(false, 'f' as u32, &[RIGHT, RIGHT, RIGHT, LEFT]);
    assert_eq!(walk[0], (vec![FILE], 701, FILE, 0x80), "opened");
    assert_eq!(walk[1], (vec![EDIT], 703, EDIT, 0x80));
    assert_eq!(walk[2], (vec![VIEW], 704, VIEW, 0x80));
    assert_eq!(walk[3], (vec![sys], RESTORE, sys, 0x2083), "Right from the last item: the system menu");
    assert_eq!(walk[4], (vec![VIEW], 704, VIEW, 0x80), "and Left from there the last item again");
    // Under the caption's icon: the window's left frame (8), below
    // the icon (Windows: 128, top 150).
    assert_eq!((places[3][0].0, places[3][0].2), (128, 150));
    let (walk, ..) = bar_walk(false, 'f' as u32, &[DOWN, RIGHT, RIGHT, LEFT, LEFT, LEFT]);
    assert_eq!(walk[1], (vec![FILE], 1, FILE, 0x90), "Down: Recent");
    assert_eq!(walk[2], (vec![FILE, RECENT], 711, RECENT, 0x80), "Right: its submenu");
    assert_eq!(walk[3], (vec![EDIT], 703, EDIT, 0x80));
    assert_eq!(walk[4], (vec![FILE], 701, FILE, 0x80));
    assert_eq!(walk[5], (vec![sys], RESTORE, sys, 0x2083), "Left from the first item");
    assert_eq!(walk[6], (vec![VIEW], 704, VIEW, 0x80));
}

/// The same in a WS_EX_LAYOUTRTL window (run 50333635996), whose
/// keys are turned round: Right from File is the system menu (at
/// the window's right, ending at the icon's right: 227..412 of a
/// window 120..420 there), then View, then Edit.
#[test]
fn a_mirrored_bars_ring_goes_the_other_way() {
    let (walk, places, sys) = bar_walk(true, 'f' as u32, &[RIGHT, RIGHT, RIGHT, LEFT]);
    assert_eq!(walk[0], (vec![FILE], 701, FILE, 0x80));
    assert_eq!(walk[1], (vec![sys], RESTORE, sys, 0x2083));
    assert_eq!(walk[2], (vec![VIEW], 704, VIEW, 0x80));
    assert_eq!(walk[3], (vec![EDIT], 703, EDIT, 0x80));
    assert_eq!(walk[4], (vec![VIEW], 704, VIEW, 0x80));
    assert_eq!((places[1][0].1, places[1][0].2), (412, 150), "its right edge inside the frame, as on Windows");
    let (walk, ..) = bar_walk(true, 'f' as u32, &[DOWN, RIGHT, RIGHT, LEFT, LEFT, LEFT]);
    assert_eq!(walk[1], (vec![FILE], 1, FILE, 0x90));
    assert_eq!(walk[2], (vec![sys], RESTORE, sys, 0x2083), "Right does not open Recent there");
    assert_eq!(walk[3], (vec![VIEW], 704, VIEW, 0x80));
    assert_eq!(walk[4], (vec![sys], RESTORE, sys, 0x2083));
    assert_eq!(walk[5], (vec![FILE], 701, FILE, 0x80));
    assert_eq!(walk[6], (vec![EDIT], 703, EDIT, 0x80));
}

/// #864 (run 50333635996, "the bar alone (SC_KEYMENU, 0); Right,
/// Left, Left, Down"): F10 or Alt alone selects the bar's first item
/// with no popup (flags 0090) and tells the owner; Right and Left
/// move along the bar, to the system menu at its ends (item 0,
/// flags 2090); Down opens what is selected.
#[test]
fn the_bar_alone_is_selected_and_walked_without_a_popup() {
    let (walk, _, sys) = bar_walk(false, 0, &[RIGHT, LEFT, LEFT, DOWN]);
    assert_eq!(walk[0], (vec![], 0, BAR, 0x90), "opened");
    assert_eq!(walk[1], (vec![], 1, BAR, 0x90));
    assert_eq!(walk[2], (vec![], 0, BAR, 0x90));
    assert_eq!(walk[3], (vec![], 0, SYS_PLACE, 0x2090), "the system menu, not opened");
    assert_eq!(walk[4], (vec![sys], RESTORE, sys, 0x2083), "Down opens it");
    let (walk, _, sys) = bar_walk(true, 0, &[RIGHT, LEFT, LEFT, DOWN]);
    assert_eq!(walk[0], (vec![], 0, BAR, 0x90));
    assert_eq!(walk[1], (vec![], 0, SYS_PLACE, 0x2090));
    assert_eq!(walk[2], (vec![], 0, BAR, 0x90));
    assert_eq!(walk[3], (vec![], 1, BAR, 0x90));
    assert_eq!(walk[4], (vec![EDIT], 703, EDIT, 0x80));
}

/// #897 (Windows Server 2022 and 2025, windows-oracle run
/// 50468784227 of scripts/windows-oracle/wrap897.c, kept as
/// testdata/wrap897-windows.txt): every menu bar Windows laid out
/// there, laid out here from its items' widths. A bar of 9 in
/// windows from 400 wide (two rows) to 136 (five), under four
/// frames; a bar of 6 with MF_MENUBREAK or MF_MENUBARBREAK on its
/// fourth (a row from there on) and with MF_HELP on its last or
/// its fourth (from there on at the bar's right, those in the last
/// row). An item goes to the next row when it would end past the
/// bar's right edge; rows are 19 high; the client area starts a
/// pixel under the last.
#[test]
fn a_menu_bar_wraps_where_windows_wraps_it() {
    const ORACLE: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
    let section: Vec<&str> = ORACLE.lines().skip_while(|l| !l.starts_with("a menu bar that wraps")).take_while(|l| !l.starts_with("a list view")).collect();
    let numbers = |text: &str| text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|word| word.parse::<i32>().ok()).collect::<Vec<i32>>();
    let (mut flags, mut laid_out, mut wrapped) = ((usize::MAX, 0), 0, 0);
    for line in section {
        match line.trim() {
            "the fourth of 6 with MF_MENUBREAK" => flags = (3, MF_MENUBREAK),
            "the fourth of 6 with MF_MENUBARBREAK" => flags = (3, MF_MENUBARBREAK),
            "the last of 6 with MF_HELP (right-justified)" => flags = (5, MF_HELP),
            "the fourth of 6 with MF_HELP" => flags = (3, MF_HELP),
            "other frames, each 150 wide with the bar of 9:" => flags = (usize::MAX, 0),
            _ => {}
        }
        let Some((head, items)) = line.split_once("; items 0: ") else { continue };
        // "window W x H, client W x H at X,Y; the bar L T R B".
        let head = numbers(head.split_once(": window ").unwrap().1);
        let (width, client_top) = (head[0], head[5]);
        // Each item: its index (but the first's) and its rectangle.
        let items = numbers(&format!("0: {items}"));
        let windows: Vec<Rect> = items.chunks_exact(5).map(|item| Rect::new(item[1], item[2], item[3], item[4])).collect();
        let (frame, top) = (windows[0].left, windows[0].top);
        let given: Vec<(i32, u32)> = windows.iter().enumerate().map(|(index, rect)| (rect.width(), if index == flags.0 { flags.1 } else { 0 })).collect();
        let (rects, rows) = bar_layout(&given, width - 2 * frame);
        for (index, (rect, windows)) in rects.iter().zip(&windows).enumerate() {
            // (An MF_HELP item in a row before the last, in the
            // window 130 wide: Windows puts it left of the bar.)
            if windows.left < frame {
                assert_eq!((index, flags, width), (3, (3, MF_HELP), 136), "{line}");
                continue;
            }
            assert_eq!(rect.offset(frame, top), *windows, "item {index} of {line}");
        }
        assert_eq!(rows, (windows.iter().map(|r| r.bottom).max().unwrap() - top) / BAR_ROW, "{line}");
        // The client area under the rows the window was last laid
        // out for (an item appended or removed: not before
        // DrawMenuBar; WS_EX_CLIENTEDGE: its edge under them).
        let stale = line.contains("the bar -300");
        if !stale {
            assert_eq!(client_top, top + rows * BAR_ROW + 1 + if line.contains("WS_EX_CLIENTEDGE") { 2 } else { 0 }, "{line}");
        }
        laid_out += 1;
        wrapped += usize::from(rows > 1);
    }
    assert!(laid_out >= 30 && wrapped >= 25, "{laid_out} bars, {wrapped} wrapped");
    // No items, and one wider than the bar: a row of its own.
    assert_eq!(bar_layout(&[], 100), (vec![], 0));
    assert_eq!(bar_layout(&[(150, 0), (150, 0)], 100), (vec![Rect::new(0, 0, 150, 19), Rect::new(0, 19, 150, 38)], 2));
    assert_eq!(bar_layout(&[(50, 0), (50, 0)], 100).1, 1, "as wide as the bar: it fits");
}

/// #897: a window whose menu bar is too narrow for its items. Its
/// third item is in a second row, 19 under the first; the window's
/// client area is 19 lower and that much less high; GetMenuItemRect
/// and GetMenuBarInfo say the rows (the bar: from the first row's
/// top to the last's bottom, as wide as the window inside its
/// frame); the keys go through the items in their order, row after
/// row, then the system menu; a popup opens under its item's row.
/// The rows are laid out when the window is (`sync_bar_rows`).
#[test]
fn a_window_too_narrow_for_its_menu_bar_has_it_in_rows() {
    const OBJID_MENU: u32 = 0xFFFF_FFFD;
    let narrow = |rtl: bool| {
        let ctx = framed(rtl);
        let one_row = bar_rects(&ctx.shared.borrow(), 0x10);
        assert!(one_row.iter().all(|r| r.top == one_row[0].top));
        // As wide as File and Edit and all of View but a pixel.
        let width = 2 * 8 + one_row.iter().map(Rect::width).sum::<i32>() - 1;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.window_mut(0x10).unwrap().width = width;
            assert!(sync_bar_rows(&mut shared, 0x10), "the rows changed");
            assert!(!sync_bar_rows(&mut shared, 0x10));
        }
        (ctx, one_row, width)
    };
    let (ctx, one_row, width) = narrow(false);
    let top = 120 + 8 + CAPTION_HEIGHT;
    {
        let shared = ctx.shared.borrow();
        let rects = bar_rects(&shared, 0x10);
        assert_eq!(rects[..2], one_row[..2], "File and Edit where they were");
        assert_eq!(rects[2], Rect::sized(120 + 8, top + 19, one_row[2].width(), 19), "View under File");
        let window = shared.gui.window(0x10).unwrap();
        assert_eq!(window.menu_rows, 1, "a row beyond the first");
        assert_eq!(user::nc_insets(window), (8, 8 + CAPTION_HEIGHT + user::MENU_HEIGHT + 19, 8, 8));
        assert_eq!(user::client_size(window), (width - 16, 200 - 16 - CAPTION_HEIGHT - user::MENU_HEIGHT - 19));
        assert_eq!(item_rect(&shared, 0x10, BAR, 2), Some(rects[2]), "GetMenuItemRect");
        let whole = bar_info(&shared, 0x10, OBJID_MENU, 0).unwrap();
        assert_eq!(whole.rect, Rect::new(120 + 8, top, 120 + width - 8, top + 2 * 19), "GetMenuBarInfo: both rows");
        assert_eq!(bar_info(&shared, 0x10, OBJID_MENU, 3).unwrap().rect, rects[2]);
    }
    // The keys: File, Edit, View (in the second row), the system
    // menu, File; and back.
    let (walk, _, sys) = walk_bar(ctx, 0, &[RIGHT, RIGHT, RIGHT, RIGHT, LEFT, LEFT]);
    let seen: Vec<(u32, u32)> = walk.iter().map(|step| (step.1, step.2)).collect();
    assert_eq!(seen, [(0, BAR), (1, BAR), (2, BAR), (0, SYS_PLACE), (0, BAR), (0, SYS_PLACE), (2, BAR)]);
    // View's popup: under the second row, at View's left.
    let (ctx, ..) = narrow(false);
    let (walk, places, _) = walk_bar(ctx, 'v' as u32, &[]);
    assert_eq!(walk[0], (vec![VIEW], 704, VIEW, 0x80));
    assert_eq!((places[0][0].0, places[0][0].2), (120 + 8, top + 2 * 19));
    // A mirrored window's rows run from its right.
    let (ctx, one_row, width) = narrow(true);
    let shared = ctx.shared.borrow();
    let rects = bar_rects(&shared, 0x10);
    assert_eq!(rects[0].right, 120 + width - 8, "File at the right");
    assert_eq!(rects[1].right, rects[0].left);
    assert_eq!(rects[2], Rect::sized(120 + width - 8 - one_row[2].width(), top + 19, one_row[2].width(), 19), "View under File");
}

/// #922: MenuItemFromPoint is the item whose rectangle holds the
/// point. Every run Windows printed (Server 2022 and 2025; a menu
/// bar of three rows in run 50468784227, an open popup with a
/// separator and a grayed item in run 50481905052), answered from the
/// items' rectangles it printed with them: -1 on the frame, right of
/// a row's last item, on the line under the bar's rows and on a
/// popup's edge of 3.
#[test]
fn menu_item_from_point_is_the_item_whose_rectangle_holds_the_point() {
    let numbers = |text: &str| text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|word| word.parse::<i32>().ok()).collect::<Vec<i32>>();
    // "… items 0: L T R B 1: L T R B …".
    let items = |line: &str| numbers(&format!("0: {}", line.split_once("items 0: ").unwrap().1)).chunks_exact(5).map(|item| Rect::new(item[1], item[2], item[3], item[4])).collect::<Vec<Rect>>();
    // "… along y = 40: 0..8=-1 8..40=0 …": each run's points.
    let replay = |rects: &[Rect], line: &str| {
        let (head, runs) = line.rsplit_once(": ").unwrap();
        let (horizontal, at) = (head.contains("along y = "), *numbers(head.rsplit_once("= ").unwrap().1).first().unwrap());
        let mut points = 0;
        for run in runs.split(' ') {
            let (range, item) = run.split_once('=').unwrap();
            let (from, to) = range.split_once("..").unwrap();
            for along in from.parse::<i32>().unwrap()..to.parse::<i32>().unwrap() {
                let (x, y) = if horizontal { (along, at) } else { (at, along) };
                assert_eq!(rect_at(rects, x, y), item.parse::<i32>().unwrap(), "{x},{y} of {line}");
                points += 1;
            }
        }
        points
    };
    // The bar: the window's first lines (its rectangles and the
    // runs are from the window's corner).
    let bar: Vec<&str> = include_str!("../../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt").lines().take(20).collect();
    let rects = items(bar.iter().find(|line| line.trim_start().starts_with("as made:")).unwrap());
    let runs: Vec<&&str> = bar.iter().filter(|line| line.trim_start().starts_with("MenuItemFromPoint along")).collect();
    assert_eq!(runs.len(), 5);
    assert_eq!(runs.iter().map(|line| replay(&rects, line)).sum::<usize>(), 5 * 200);
    // The popup, asked of its owner, of no window, of its own window
    // and of the desktop: the same.
    let popup: Vec<&str> = include_str!("../../../../otw-win32-core/src/win32/testdata/track925-windows.txt").lines().skip_while(|line| line.trim() != "open:").take_while(|line| !line.contains("TrackPopupMenu gave")).collect();
    let rects = items(popup.iter().find(|line| line.contains("the popup's window")).unwrap());
    assert_eq!(rects.len(), 5);
    let runs: Vec<&&str> = popup.iter().filter(|line| line.contains(", popup) along")).collect();
    assert_eq!(runs.len(), 15);
    assert!(["(owner, popup)", "(0, popup)", "(the popup's window, popup)", "(the desktop, popup)"].iter().all(|who| runs.iter().any(|line| line.contains(who))));
    assert!(runs.iter().map(|line| replay(&rects, line)).sum::<usize>() > 1500);
    // What is not there: -1 everywhere.
    let none: Vec<&str> = include_str!("../../../../otw-win32-core/src/win32/testdata/track925-windows.txt").lines().skip_while(|line| !line.starts_with("MenuItemFromPoint over a popup")).filter(|line| line.contains("=-1") && !line.contains("=0")).collect();
    for who in ["(owner, popup) along y = 310", "(0, the bar)", "(the desktop, the bar)", "(owner, 0)", "(owner, a submenu not open)", "(owner, another popup menu, not open)", "(owner, not a menu)", "(owner, popup) over the owner's bar"] {
        assert!(none.iter().any(|line| line.contains(who)), "{who}");
    }
}

/// #922: the same of OTW's own menus. A window's bar is asked of
/// that window only; an open popup of any; a menu that is not open,
/// no menu and what is no menu are -1. Through USER32, a point is
/// two arguments (one in a 64-bit program, split by `x64`).
#[test]
fn menu_item_from_point_tells_a_bar_and_an_open_popup() {
    let ctx = framed(false);
    {
        let shared = ctx.shared.borrow();
        let rects = bar_rects(&shared, 0x10);
        for (index, rect) in rects.iter().enumerate() {
            assert_eq!(item_from_point(&shared, 0x10, BAR, rect.left, rect.top), index as i32);
            assert_eq!(item_from_point(&shared, 0x10, BAR, rect.right - 1, rect.bottom - 1), index as i32);
            assert_eq!(item_from_point(&shared, 0x10, BAR, rect.left, rect.bottom), -1, "the line under the row");
            assert_eq!(item_from_point(&shared, 0, BAR, rect.left, rect.top), -1, "of no window");
            assert_eq!(item_from_point(&shared, 0x77, BAR, rect.left, rect.top), -1, "of another window");
            assert_eq!(item_from_point(&shared, 0x10, 0, rect.left, rect.top), -1, "no menu");
            assert_eq!(item_from_point(&shared, 0x10, FILE, rect.left, rect.top), -1, "a popup that is not open");
        }
        assert_eq!(item_from_point(&shared, 0x10, BAR, rects[0].left - 1, rects[0].top), -1, "the frame");
        assert_eq!(item_from_point(&shared, 0x10, BAR, rects[2].right, rects[2].top), -1, "right of the last item");
    }
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let rect = bar_rects(&ctx.shared.borrow(), 0x10)[1];
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, x: i32, y: i32| crate::win32::xp_user::dispatch(&ctx, memory, "MenuItemFromPoint", &[0x10, BAR, x as u32, y as u32]).unwrap();
    let answer = call(&mut memory, rect.left + 1, rect.top + 1);
    assert_eq!((answer.value, answer.arg_count), (1, 4));
    assert_eq!(call(&mut memory, rect.left + 1, rect.top - 1).value, u32::MAX);
    // An open popup: its rows, whatever the window; its edge: -1.
    let (ctx, ..) = with_popup(false);
    let shared = ctx.shared.borrow();
    for item in 0..3 {
        let row = item_rect(&shared, 0, 0x500, item).unwrap();
        for hwnd in [0x10, 0, 0x90, 0x77] {
            assert_eq!(item_from_point(&shared, hwnd, 0x500, row.left, row.top), item as i32);
            assert_eq!(item_from_point(&shared, hwnd, 0x500, row.right - 1, row.bottom - 1), item as i32);
            assert_eq!(item_from_point(&shared, hwnd, 0x500, row.left - 1, row.top), -1, "the popup's edge");
        }
    }
    assert_eq!(item_from_point(&shared, 0x10, 0x500, 300, 200), -1, "its corner");
    assert_eq!(item_from_point(&shared, 0x10, 0x501, 310, 210), -1, "a submenu that is not open");
    assert_eq!(item_from_point(&shared, 0x10, 0x12345, 310, 210), -1, "no menu");
}

/// The ring itself; a window with no system menu goes round its
/// bar's items alone.
#[test]
fn the_ring_steps_through_the_system_menu_when_there_is_one() {
    assert_eq!([ring_step(3, true, 2, 1), ring_step(3, true, SYS_HOT, 1), ring_step(3, true, 0, -1), ring_step(3, true, SYS_HOT, -1)], [SYS_HOT, 0, SYS_HOT, 2]);
    assert_eq!([ring_step(3, false, 2, 1), ring_step(3, false, 0, -1), ring_step(3, false, 1, 1)], [0, 2, 2]);
    assert_eq!([ring_step(3, true, -1, 1), ring_step(3, true, -1, -1)], [0, 2], "from none: the first, the last");
    assert_eq!(ring_step(0, false, -1, 1), -1);
}

/// #864 (run 50333635996): GetMenuBarInfo(OBJID_SYSMENU) is the
/// caption's icon, a square as high as the caption inside the frame
/// (8 8 30 30 from the window's corner there, 270 8 292 30 in a
/// mirrored window 300 wide), for item 0 and item 1 alike, and the
/// system menu; nothing focused, no popup.
#[test]
fn get_menu_bar_info_tells_the_system_menus_icon() {
    const OBJID_SYSMENU: u32 = 0xFFFF_FFFF;
    let side = user::CAPTION_BUTTON.1;
    assert_eq!(side, 22, "30 - 8 on Windows");
    for (rtl, left) in [(false, 120 + 8), (true, 420 - 8 - side)] {
        let ctx = framed(rtl);
        ensure_sys_menu(&ctx, 0x10);
        let sys = sys_menu(&ctx, 0x10);
        let shared = ctx.shared.borrow();
        let want = BarInfo { rect: Rect::sized(left, 128, side, side), menu: sys, popup: 0, bar_focused: false, focused: false };
        assert_eq!(bar_info(&shared, 0x10, OBJID_SYSMENU, 0), Ok(want), "rtl {rtl}");
        assert_eq!(bar_info(&shared, 0x10, OBJID_SYSMENU, 1), Ok(want));
    }
    let (ctx, ..) = with_popup(false);
    assert_eq!(bar_info(&ctx.shared.borrow(), 0x10, OBJID_SYSMENU, 0), Err(0), "a window with no caption");
}

/// EndMenu ends a menu that is up, and is nothing with none.
#[test]
fn end_menu_marks_the_loop_to_end() {
    let (ctx, ..) = with_popup(false);
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    assert_eq!(dispatch(&ctx, &mut memory, "EndMenu", &[], 0).unwrap().value, 1);
    assert!(ended(&ctx), "the loop ends");
    assert!(!ended(&ctx), "once");
    ctx.shared.borrow_mut().gui.menu_tracking = false;
    dispatch(&ctx, &mut memory, "EndMenu", &[], 0);
    assert!(!ended(&ctx), "no menu is up");
}
/// The MIRROR guest's `frame_checks` (#822; Windows Server 2022 and
/// 2025, run 50310332519): "a mirrored window's menu bar runs from
/// its right" (GetMenuItemRect: File in the window's right half,
/// Edit ending where File starts) and "its popup ends at its item's
/// right edge"; an unmirrored window's runs from its left.
#[test]
fn a_mirrored_windows_menu_bar_runs_from_its_right() {
    const FRAMED: u32 = 0x00CF_0000; // WS_OVERLAPPEDWINDOW
    let bar = |rtl: bool| {
        let ctx = ApiContext::default();
        let mut shared = ctx.shared.borrow_mut();
        let items = vec![MenuItem { flags: MF_POPUP, text: text("&File"), submenu: 0x601, ..Default::default() }, MenuItem { flags: MF_POPUP, text: text("&Edit"), submenu: 0x602, ..Default::default() }];
        shared.gui.menus.insert(0x600, GuestMenu { items, popup: false });
        let ex_style = if rtl { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorCtl".into(), x: 120, y: 120, width: 300, height: 200, style: FRAMED, ex_style, menu: 0x600, visible: true, ..Default::default() });
        (item_rect(&shared, 0x10, 0x600, 0).unwrap(), item_rect(&shared, 0x10, 0x600, 1).unwrap())
    };
    let (first, second) = bar(true);
    assert!(first.right > 120 + 150 && first.right <= 420, "File at the window's right: {first:?}");
    assert_eq!(second.right, first.left, "Edit to its left");
    assert_eq!(bar_popup_left(true, first, 127) + 127, first.right, "File's popup ends at its right edge");
    let (plain_first, plain_second) = bar(false);
    assert!(plain_first.left >= 120 && plain_first.right < 120 + 150, "{plain_first:?}");
    assert_eq!(plain_second.left, plain_first.right);
    assert_eq!((first.width(), second.width()), (plain_first.width(), plain_second.width()));
    assert_eq!(first.left - 120, 420 - plain_first.right, "the mirror image in the window");
}
