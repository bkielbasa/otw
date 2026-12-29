//! The menu a window class names (`lpszMenuName`): the class keeps its own
//! copy, in the ANSI code page and in UTF-16 (#2709).
//!
//! As measured on Windows Server 2025 (scripts/windows-oracle/cls2709.c,
//! testdata/cls2709-windows.txt): whichever of RegisterClassA, W, ExA and
//! ExW made the class, the caller's string may be gone once it returned; a
//! window made later has the menu. GetClassInfo and
//! GetClassLongPtr(GCLP_MENUNAME) give the text in the called function's
//! own character set, at the same address each time.
//! SetClassLongPtr(GCLP_MENUNAME) copies too, and the pointer it answers is
//! the name before, still readable. A number (MAKEINTRESOURCE) is kept and
//! given back as it is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::unicode;

/// Where a class's menu name is in the process: a number under 0x10000 as
/// it is, or the class's copies of a text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuName {
    pub ansi: u32,
    pub wide: u32,
}

impl MenuName {
    /// What the A or the W functions answer.
    pub fn of(self, wide: bool) -> u32 {
        if wide { self.wide } else { self.ansi }
    }

    fn is_text(self) -> bool {
        self.ansi >= 0x10000
    }
}

/// A copy of the menu name at `va` (whole; ANSI or UTF-16), for a class to
/// keep.
pub fn copied(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> MenuName {
    if va < 0x10000 {
        return MenuName { ansi: va as u32, wide: va as u32 };
    }
    let (narrow, units) = if wide {
        let units = unicode::read_wstr_at(memory, va);
        (unicode::wide_to_ansi(&units), units)
    } else {
        let narrow = crate::win32::read_cstr_at(memory, va);
        let units = unicode::ansi_to_wide(&narrow);
        (narrow, units)
    };
    let copies = {
        let heap = &ctx.shared.borrow().heap;
        (heap.alloc(narrow.len() as u32 + 1), heap.alloc(units.len() as u32 * 2 + 2))
    };
    let (Some(ansi), Some(wide)) = copies else { return MenuName::default() };
    let _ = memory.write_bytes(ansi, &[&narrow[..], &[0]].concat());
    unicode::write_wide(memory, wide, &units, true);
    MenuName { ansi, wide }
}

/// The class is gone: its copies too.
pub fn released(ctx: &ApiContext, name: MenuName) {
    if name.is_text() {
        let heap = &ctx.shared.borrow().heap;
        heap.free(name.ansi);
        heap.free(name.wide);
    }
}

/// SetClassLong(Ptr)A/W(window, GCLP_MENUNAME, `va`): the name before. Its
/// copies are not freed: a program may put back what it was answered.
pub fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, va: u64, wide: bool) -> u32 {
    if class_of_window_mut(&mut ctx.shared.borrow_mut().gui, hwnd).is_none() {
        return 0;
    }
    let name = copied(ctx, memory, va, wide);
    let mut shared = ctx.shared.borrow_mut();
    class_of_window_mut(&mut shared.gui, hwnd).map_or(0, |c| core::mem::replace(&mut c.menu, name).of(wide))
}

/// Give the class named by the ANSI string or atom at `class`, just
/// registered through a W function with an ANSI copy of its names, the menu
/// name as it was in UTF-16.
pub fn name_class(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: u32, va: u64) {
    let class = class_name_from(ctx, memory, class.into());
    let name = copied(ctx, memory, va, true);
    // (The newest of the name is the one just registered, #2716.)
    let before = ctx.shared.borrow_mut().gui.classes.iter_mut().rfind(|c| c.name.eq_ignore_ascii_case(&class)).map(|c| core::mem::replace(&mut c.menu, name));
    released(ctx, before.unwrap_or(name));
}

/// The menu name of the class named by the ANSI string or atom at `class`,
/// for GetClassInfoW of `module`.
pub fn wide_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: u32, module: u64) -> u32 {
    let class = class_name_from(ctx, memory, class.into());
    let module = crate::win32::vmem::images::internal_address(ctx, memory, module);
    class_lookup::class_for_info(&ctx.shared.borrow().gui, &class, module).map_or(0, |c| c.menu.wide)
}
