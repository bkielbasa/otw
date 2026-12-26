//! A submenu destroyed while its item names it, against Windows' answers
//! to `gui2261b.c`'s `deadsub` part (testdata/gui2261b-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{dispatch, tracking::track_popup, MF_POPUP};
use crate::win32::gui2261b_lines::printed;
use crate::win32::{user, ApiContext, GuestMemory, GuestMenu, GuestWindow, MenuItem, RawInput};

const TOP: u32 = 0x500;
const SUB: u32 = 0x501;
const OWNER: u32 = 0x10;
const LEAF: u32 = 0x4567;
const TPM_RETURNCMD: u32 = 0x100;
const CASE: &str = "deadsub destroyed submenu, down right return";

/// The probe's owner: at each WM_ENTERIDLE of the menu it presses its
/// keys again, and ends the menu at the 25th.
struct Owner<'a> {
    ctx: &'a ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
    keys: &'a [u32],
    idles: usize,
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
        if args[1] == user::WM_ENTERIDLE {
            self.idles += 1;
            if self.idles > 24 {
                let ctx = self.ctx;
                dispatch(ctx, self, "EndMenu", &[], 0);
            } else {
                for &vk in self.keys {
                    self.ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down: true, ch: None, origin: None, given: None });
                }
            }
        }
        Some(0)
    }
}

/// The probe's menus: a popup whose one item is a submenu with a leaf.
fn menus() -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        let text = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        shared.gui.menus.insert(TOP, GuestMenu { items: vec![MenuItem { flags: MF_POPUP, text: text("sub"), submenu: SUB, ..Default::default() }], popup: true });
        shared.gui.menus.insert(SUB, GuestMenu { items: vec![MenuItem { id: LEAF, text: text("leaf"), ..Default::default() }], popup: true });
        shared.gui.windows.push(GuestWindow { hwnd: OWNER, class: "Owner".into(), width: 200, height: 100, style: 0x8000_0000, wndproc: 0x7000_0000, visible: true, ..Default::default() });
    }
    ctx
}

fn call(ctx: &ApiContext, name: &str, args: &[u32]) -> u32 {
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    dispatch(ctx, &mut memory, name, args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// user32's menu test did not return from TrackPopupMenu: the submenu
/// it had destroyed opened nothing, so its keys chose nothing.
#[test]
fn a_destroyed_submenu_still_opens_from_its_item() {
    let ctx = menus();
    ctx.shared.borrow_mut().last_error = 0;
    let first = call(&ctx, "DestroyMenu", &[SUB]);
    let again = call(&ctx, "DestroyMenu", &[SUB]);
    printed(&format!("{CASE}: DestroyMenu(sub)={first} again={again} err={}", ctx.shared.borrow().last_error));
    // No menu to the program, but its item's popup still.
    assert_eq!(call(&ctx, "IsMenu", &[SUB]), 0);
    assert_eq!(call(&ctx, "GetMenuItemCount", &[SUB]) as i32, -1);
    assert_eq!(call(&ctx, "GetSubMenu", &[TOP, 0]), SUB);
    assert_eq!(call(&ctx, "IsMenu", &[TOP]), 1);
    // Down, Right, Return: the leaf is chosen at once.
    let keys = [0x28, 0x27, 0x0D];
    let mut owner = Owner { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), keys: &keys, idles: 0 };
    let chosen = track_popup(&ctx, &mut owner, TOP, TPM_RETURNCMD, 100, 100, OWNER);
    printed(&format!("{CASE}: TrackPopupMenu={chosen:#x} err=0 idles={}", owner.idles));
    // It goes with the menu that names it.
    assert_eq!(call(&ctx, "DestroyMenu", &[TOP]), 1);
    assert!(ctx.shared.borrow().gui.menus.is_empty());
}

#[test]
fn a_menu_no_item_names_is_dropped_with_its_submenus() {
    let ctx = menus();
    assert_eq!(call(&ctx, "DestroyMenu", &[TOP]), 1);
    assert!(ctx.shared.borrow().gui.menus.is_empty());
    assert_eq!(call(&ctx, "IsMenu", &[SUB]), 0);
    assert_eq!(call(&ctx, "DestroyMenu", &[SUB]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1401);
}
