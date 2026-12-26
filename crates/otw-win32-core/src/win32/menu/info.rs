//! GetMenuInfo and SetMenuInfo (#1914: Sublime Text sets its menus'
//! MENUINFO), as Windows answers them (`api1914.c`'s `mi-*` lines, run
//! 51587627109, replayed by `info_tests`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const MIM_MAXHEIGHT: u32 = 0x1;
const MIM_BACKGROUND: u32 = 0x2;
const MIM_HELPID: u32 = 0x4;
const MIM_MENUDATA: u32 = 0x8;
const MIM_STYLE: u32 = 0x10;
const MIM_APPLYTOSUBMENUS: u32 = 0x8000_0000;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_MENU_HANDLE: u32 = 1401;

/// A menu's MENUINFO: all zero for a new one.
#[derive(Clone, Copy, Default)]
struct Info {
    style: u32,
    max_height: u32,
    brush: u64,
    help: u32,
    data: u64,
}

/// The menus' MENUINFO, by handle.
#[derive(Default)]
struct Infos(HashMap<u32, Info>);

/// MENUINFO's size and its fields' offsets in a process whose pointers
/// are `ptr` bytes: (size, brush, help id, menu data).
fn layout(ptr: u32) -> (u32, u64, u64, u64) {
    if ptr == 8 { (40, 16, 24, 32) } else { (28, 16, 20, 24) }
}

fn read_ptr(memory: &mut dyn GuestMemory, at: u64, ptr: u32) -> u64 {
    if ptr == 8 { memory.read_u64_at(at).unwrap_or(0) } else { u64::from(memory.read_u32_at(at).unwrap_or(0)) }
}

fn write_ptr(memory: &mut dyn GuestMemory, at: u64, ptr: u32, value: u64) {
    if ptr == 8 {
        let _ = memory.write_u64_at(at, value);
    } else {
        let _ = memory.write_u32_at(at, value as u32);
    }
}

/// `name` (GetMenuInfo or SetMenuInfo) of (menu, &info): its BOOL. The
/// MENUINFO whole: a 64-bit program's may be above 4 GiB (#2168).
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let (menu, at) = (args[0], crate::win32::x64::whole_arg(ctx, args, 1));
    // (NULL: FALSE, the last error left as it was.)
    if at == 0 {
        return 0;
    }
    let ptr = memory.ptr_size();
    let (size, brush_at, help_at, data_at) = layout(ptr);
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        0
    };
    // The size first, then the mask (a set's), then the menu.
    if memory.read_u32_at(at) != Some(size) {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let mask = memory.read_u32_at(at + 4).unwrap_or(0);
    let set = name == "SetMenuInfo";
    if set && mask & !(MIM_MAXHEIGHT | MIM_BACKGROUND | MIM_HELPID | MIM_MENUDATA | MIM_STYLE | MIM_APPLYTOSUBMENUS) != 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    if !super::destroyed::is_menu(&ctx.shared.borrow().gui, menu) {
        return fail(ERROR_INVALID_MENU_HANDLE);
    }
    if !set {
        let info = ctx.shared.borrow().ext.get::<Infos>().0.get(&menu).copied().unwrap_or_default();
        // Only the fields the mask names are written.
        if mask & MIM_STYLE != 0 {
            let _ = memory.write_u32_at(at + 8, info.style);
        }
        if mask & MIM_MAXHEIGHT != 0 {
            let _ = memory.write_u32_at(at + 12, info.max_height);
        }
        if mask & MIM_BACKGROUND != 0 {
            write_ptr(memory, at + brush_at, ptr, info.brush);
        }
        if mask & MIM_HELPID != 0 {
            let _ = memory.write_u32_at(at + help_at, info.help);
        }
        if mask & MIM_MENUDATA != 0 {
            write_ptr(memory, at + data_at, ptr, info.data);
        }
        return 1;
    }
    let style = memory.read_u32_at(at + 8).unwrap_or(0);
    let max_height = memory.read_u32_at(at + 12).unwrap_or(0);
    let brush = read_ptr(memory, at + brush_at, ptr);
    let help = memory.read_u32_at(at + help_at).unwrap_or(0);
    let data = read_ptr(memory, at + data_at, ptr);
    let mut shared = ctx.shared.borrow_mut();
    // MIM_APPLYTOSUBMENUS: what is set goes to the menus below too (the
    // style and background measured).
    let mut menus = vec![menu];
    if mask & MIM_APPLYTOSUBMENUS != 0 {
        let mut next = 0;
        while next < menus.len() && menus.len() < 256 {
            let subs: Vec<u32> = shared.gui.menus.get(&menus[next]).map(|m| m.items.iter().map(|i| i.submenu).filter(|&s| s != 0).collect()).unwrap_or_default();
            menus.extend(subs.into_iter().filter(|s| !menus.contains(s)).collect::<Vec<_>>());
            next += 1;
        }
    }
    let infos = &mut shared.ext.get_mut::<Infos>().0;
    for &target in &menus {
        let info = infos.entry(target).or_default();
        if mask & MIM_STYLE != 0 {
            info.style = style;
        }
        if mask & MIM_BACKGROUND != 0 {
            info.brush = brush;
        }
        if mask & MIM_MAXHEIGHT != 0 {
            info.max_height = max_height;
        }
        if mask & MIM_HELPID != 0 {
            info.help = help;
        }
        if mask & MIM_MENUDATA != 0 {
            info.data = data;
        }
    }
    1
}
