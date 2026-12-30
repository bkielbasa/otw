//! What a tree and a list ask of a dialog's keys (`eraseflag3004.c`, run
//! 52709329470, Windows Server 2025 and 2022): the arrows and the
//! characters, and not every key. A tree that asked for every key kept
//! Enter from "Install" on NSIS's components page (#3004).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

#[test]
fn a_tree_and_a_list_want_arrows_and_characters_and_no_more() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    for (hwnd, class) in [(0x300, "SysTreeView32"), (0x304, "SysListView32")] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: class.into(), style: 0x4000_0000, width: 100, height: 40, ..Default::default() });
    }
    assert_eq!(crate::win32::treeview::treeview_proc(&ctx, &mut memory, 0x300, 0x0087, 0, 0), 0x81, "tree");
    assert_eq!(listview_proc(&ctx, &mut memory, 0x304, 0x0087, 0, 0), 0x81, "list");
}
