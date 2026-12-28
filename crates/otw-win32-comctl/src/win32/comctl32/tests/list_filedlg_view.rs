//! #2407, #2433: the Explorer-style file dialog's folder view
//! (`filedlg_view.rs` in the core crate) with the real list view: every
//! command of its views' menu shows its view in a program with comctl32
//! version 6 (LVM_SETVIEW) and in one with version 5, which has no such
//! message (the list's style).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_2407_tile::{set_text, tile_item, words};
use super::list_icons::lv_rect;
use super::*;
use crate::win32::filedlg::view::{choose, list_of, make, tile_line, ALIGN_TO_GRID, AUTO_ARRANGE, DETAILS, VIEWS};

const TILES: u32 = 30980;

/// The dialog's folder view, `PARENT` standing for the dialog, with two
/// entries as the dialog fills them.
fn opened(ctx: &ApiContext, program: &mut Program) -> u32 {
    make(ctx, program, PARENT, true, (0, 0, 450, 283), false);
    let list = list_of(ctx, PARENT);
    assert_ne!(list, 0);
    // (`fill`'s LVITEM, with no iSubItem left of an earlier `set_text`.)
    program.write_bytes(0x5_1000, &[0; 96]).unwrap();
    fill(ctx, program, list, &[], &["deep", "one"]);
    for item in 0..2 {
        set_text(ctx, program, list, item, 2, "File folder");
        tile_line(ctx, program, list, item);
    }
    list
}

/// The view the list is in: LV_VIEW_*, 4 for tiles.
fn view_in(ctx: &ApiContext, program: &mut Program, list: u32, v6: bool) -> u32 {
    let laid = view_of(ctx, list);
    let told = send(ctx, program, list, 0x108F, 0, 0);
    assert_eq!(told, if !v6 { 0 } else if told == 4 { 4 } else { laid }, "LVM_GETVIEW");
    if told == 4 { 4 } else { laid }
}

fn header_visible(ctx: &ApiContext, list: u32) -> bool {
    ctx.shared.borrow().gui.window(header_of(ctx, list)).is_some_and(|header| header.visible)
}

fn on_screen(ctx: &ApiContext, list: u32) -> bool {
    ctx.shared.borrow().gui.window(list).unwrap().visible
}

/// For each version and width of program: the dialog opens in Details,
/// the rows one under the other below the header; each view of the menu,
/// chosen from Details and from the view before it, is the list's (Tiles
/// are large icons in version 5); the list stays on the screen.
#[test]
fn each_view_of_the_file_dialogs_menu_is_the_lists_in_both_versions() {
    for (ptr_size, v6) in [(4, false), (8, false), (4, true), (8, true)] {
        let what = format!("ptr {ptr_size}, version 6 {v6}");
        let (ctx, mut program, _) = program_list(ptr_size, 0);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let list = opened(&ctx, &mut program);
        let details = |ctx: &ApiContext, program: &mut Program| {
            assert_eq!(view_in(ctx, program, list, v6), 1, "{what}: Details");
            assert!(header_visible(ctx, list), "{what}: Details has its header");
            let (first, second) = (lv_rect(ctx, program, list, 0, 0), lv_rect(ctx, program, list, 1, 0));
            assert!(first.1 > 0 && second.1 == first.3 && second.0 == first.0, "{what}: rows: {first:?} {second:?}");
        };
        details(&ctx, &mut program);
        for from_details in [true, false] {
            for (command, name, view) in VIEWS {
                if from_details {
                    assert!(choose(&ctx, &mut program, PARENT, DETAILS));
                    details(&ctx, &mut program);
                }
                assert!(choose(&ctx, &mut program, PARENT, command), "{what}: {name}");
                let expected = if view == 4 && !v6 { 0 } else { view };
                assert_eq!(view_in(&ctx, &mut program, list, v6), expected, "{what}: {name}");
                assert_eq!(header_visible(&ctx, list), view == 1, "{what}: {name}: the header");
                assert!(on_screen(&ctx, list), "{what}: {name}: the list is on the screen");
            }
        }
    }
}

/// A program's next dialog comes up in the view chosen last, Tiles too.
#[test]
fn the_next_file_dialog_is_in_the_view_chosen_last_in_both_versions() {
    for v6 in [false, true] {
        for (command, name, view) in VIEWS {
            let (ctx, mut program, _) = program_list(4, 0);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            let first = opened(&ctx, &mut program);
            assert!(choose(&ctx, &mut program, PARENT, command));
            user::destroy_window(&ctx, &mut program, first);
            let list = opened(&ctx, &mut program);
            assert_ne!(list, first);
            assert_eq!(view_in(&ctx, &mut program, list, v6), if view == 4 && !v6 { 0 } else { view }, "version 6 {v6}: {name}");
        }
    }
}

/// Auto arrange and Align to grid leave the view as it is and the list
/// on the screen, off and on again.
#[test]
fn the_file_dialogs_switches_keep_the_view_in_both_versions() {
    for v6 in [false, true] {
        let (ctx, mut program, _) = program_list(4, 0);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let list = opened(&ctx, &mut program);
        for (command, view) in [(30983, 2), (TILES, if v6 { 4 } else { 0 })] {
            assert!(choose(&ctx, &mut program, PARENT, command));
            for (switch, on) in [(AUTO_ARRANGE, false), (ALIGN_TO_GRID, false), (AUTO_ARRANGE, true), (ALIGN_TO_GRID, true)] {
                assert!(choose(&ctx, &mut program, PARENT, switch));
                assert_eq!(view_in(&ctx, &mut program, list, v6), view, "version 6 {v6}: {command}, {switch}");
                assert!(on_screen(&ctx, list), "version 6 {v6}: {command}, {switch}");
                if switch == AUTO_ARRANGE {
                    assert_eq!(ctx.shared.borrow().gui.window(list).unwrap().style & LVS_AUTOARRANGE != 0, on);
                }
            }
        }
    }
}

/// A tile shows the entry's type under its name: the subitem of the Type
/// column, in programs of both widths; a tile has the room for that line
/// with nothing more asked (LVM_GETTILEVIEWINFO: one line).
#[test]
fn the_file_dialogs_tiles_show_the_type_under_the_name() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, _) = program_list(ptr_size, 0);
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let list = opened(&ctx, &mut program);
        assert!(choose(&ctx, &mut program, PARENT, TILES));
        for item in 0..2 {
            let got = 0x5_5100;
            words(&mut program, got, &[99; 8]);
            let at = tile_item(&mut program, ptr_size, item, 8, got);
            assert_eq!(send(&ctx, &mut program, list, 0x10A5, 0, at), 1, "LVM_GETTILEINFO");
            assert_eq!((program.read_u32(at + 8).unwrap(), program.read_u32(got).unwrap()), (1, 2), "ptr {ptr_size}: item {item}: one column, Type");
        }
        // LVTILEVIEWINFO: cbSize, LVTVIM_COLUMNS; cLines is the sixth.
        let at = 0x5_4000;
        words(&mut program, at, &[40, 2, 0, 0, 0, 99, 0, 0, 0, 0]);
        assert_eq!(send(&ctx, &mut program, list, 0x10A3, 0, at), 1, "LVM_GETTILEVIEWINFO");
        assert_eq!(program.read_u32(at + 20).unwrap(), 1, "ptr {ptr_size}: one line under the name");
    }
}
