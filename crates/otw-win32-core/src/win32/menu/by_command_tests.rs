//! Tests of finding an item by its command.

use crate::kernel::memory::GuestMemory;
use crate::win32::{ApiContext, GuestMenu, MenuItem};

/// #729: by command, items are searched in order, a popup's submenu
/// where the popup is (Wine's find_menu_item): Notepad++'s menu bar
/// has File > "&New\tCtrl+N" and, at its end, a "＋" with the same
/// command; GetMenuString gives File's. A popup whose submenu handle is
/// the id counts only when no item has it.
#[test]
fn a_command_is_found_depth_first_in_order() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    const BAR: u32 = 0x6000;
    const FILE: u32 = 0x6004;
    const NEW: u32 = 41001;
    {
        let mut shared = ctx.shared.borrow_mut();
        let item = |flags: u32, id: u32, text: &str, submenu: u32| MenuItem { flags, id, text: text.encode_utf16().collect(), submenu, ..Default::default() };
        shared.gui.menus.insert(FILE, GuestMenu { items: vec![item(0, NEW, "&New\tCtrl+N", 0), item(0, 41002, "&Open", 0)], popup: true });
        shared.gui.menus.insert(BAR, GuestMenu { items: vec![item(super::MF_POPUP, FILE, "&File", FILE), item(0, NEW, "+", 0), item(0, FILE, "same as a handle", 0)], popup: false });
    }
    let text = |memory: &mut crate::win32::nt6::testing::Sparse, id: u32| {
        let n = crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &crate::kernel::pe::ImportName::ByName("GetMenuStringA".into()), &[BAR, id, 0x100, 64, 0], 0).map_or(0, |o| o.value);
        String::from_utf8_lossy(&memory.read_bytes(0x100, n as usize).unwrap_or_default()).into_owned()
    };
    assert_eq!(text(&mut memory, NEW), "&New\tCtrl+N", "File's, before the bar's own");
    assert_eq!(text(&mut memory, 41002), "&Open");
    assert_eq!(text(&mut memory, FILE), "same as a handle", "an item's id before a popup's handle");
}
