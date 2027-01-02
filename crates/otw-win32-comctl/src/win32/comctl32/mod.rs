//! COMCTL32 property sheets and wizards (`PropertySheet`).
//!
//! The sheet is a dialog whose procedure is Rust (`OTW_PropSheetProc`): a
//! frame with the wizard buttons (Back, Next/Finish, Cancel) or OK, Cancel
//! and Apply, hosting the program's pages. Each page is a child dialog made
//! from the page's template when first shown, with the program's dialog
//! procedure. The sheet talks to pages with `WM_NOTIFY` (`PSN_*`; a page
//! answers through `DWL_MSGRESULT`) and pages talk to the sheet with
//! `PSM_*` messages, as in Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    controls::{self, DialogTemplate, TemplateFont, TemplateItem},
    unicode,
    user::{self, ResName},
    ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt,
};

mod propsheet;
mod listview;
mod listview_font;
mod listview_layout;
// The layout by view (#1348).
mod listview_report;
mod listview_list;
mod listview_icon;
// The tile view (#2407).
mod listview_tile;
mod listview_arrange;
mod listview_cells;
mod listview_paint;
mod listview_header;
mod listview_drag;
mod listview_click;
mod listview_change;
mod listview_delete;
mod listview_proc;
mod listview_scroll;
// The list view as the three-way comparison found it (#2222).
mod listview_focus;
// The state bits a list's parent keeps (LVM_SETCALLBACKMASK, #2356).
mod listview_state;
mod listview_looks;
// Rows the parent draws (LVS_OWNERDRAWFIXED, #2845).
mod listview_ownerdraw;
// A list's type-ahead: WM_CHAR, LVN_INCREMENTALSEARCH (#2377).
mod listview_search;

pub use self::propsheet::*;
pub use self::listview::*;
pub(crate) use self::listview_font::*;
pub use self::listview_layout::view_of;
pub(crate) use self::listview_layout::*;
use self::listview_report::*;
use self::listview_list::*;
use self::listview_icon::*;
use self::listview_tile::*;
use self::listview_arrange::*;
pub(crate) use self::listview_paint::*;
pub use self::listview_header::*;
use self::listview_drag::*;
use self::listview_click::*;
use self::listview_change::*;
use self::listview_delete::*;
pub use self::listview_proc::*;
use self::listview_scroll::*;
use self::listview_state::*;
use self::listview_looks::*;
use self::listview_search::*;

/// The common controls of a process's windows, by window (in its GUI
/// state: `GuiState::ext`, #401).
#[derive(Debug, Default)]
pub struct Controls {
    /// Open property sheets by frame window (0 while one is being created).
    pub property_sheets: std::collections::HashMap<u32, Sheet>,
    /// State of SysListView32 controls.
    pub list_views: std::collections::HashMap<u32, ListView>,
    pub tree_views: std::collections::HashMap<u32, crate::win32::treeview::TreeView>,
    pub rebars: std::collections::HashMap<u32, crate::win32::rebar::Rebar>,
    pub pagers: std::collections::HashMap<u32, crate::win32::pager::Pager>,
    pub tab_controls: std::collections::HashMap<u32, crate::win32::tabs::Tabs>,
    /// Toolbars, status bars and subclassed windows.
    pub toolbars: std::collections::HashMap<u32, crate::win32::commctrl::Toolbar>,
    pub status_bars: std::collections::HashMap<u32, crate::win32::commctrl::StatusBar>,
    /// SysHeader32 controls (a list view's column header, #534).
    pub headers: std::collections::HashMap<u32, crate::win32::header::Header>,
    pub subclasses: std::collections::HashMap<u32, crate::win32::commctrl::Subclasses>,
    /// SysDateTimePick32 and SysMonthCal32 controls (#626).
    pub date_pickers: std::collections::HashMap<u32, crate::win32::datetime::DatePicker>,
    pub month_cals: std::collections::HashMap<u32, crate::win32::monthcal::MonthCal>,
    /// msctls_updown32 controls (#635).
    pub up_downs: std::collections::HashMap<u32, crate::win32::updown::UpDown>,
    /// msctls_trackbar32 controls (#916).
    pub trackbars: std::collections::HashMap<u32, crate::win32::trackbar::Trackbar>,
    /// tooltips_class32 controls (#729), and the tooltips toolbars and
    /// status bars made themselves, by control.
    pub tooltips: std::collections::HashMap<u32, crate::win32::tooltips::Tooltip>,
    pub control_tips: std::collections::HashMap<u32, crate::win32::tooltips::ControlTip>,
    /// A control's tip text too long for NMTTDISPINFO's szText.
    pub tip_text_block: u32,
    /// The texts tooltips showed, the last few (what a test of a real
    /// program checks after its windows are gone).
    pub tips_shown: Vec<Vec<u16>>,
}
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PropertySheetW" | "PropertySheetA" | "PropertySheet" | "CreatePropertySheetPageW"
        | "CreatePropertySheetPageA" | "CreatePropertySheetPage" | "DestroyPropertySheetPage" => 1,
        "OTW_PropSheetProc" | "OTW_TabProc" | "OTW_ListViewProc" | "OTW_HeaderProc" | "OTW_LabelEditProc" | "OTW_DateTimeProc" | "OTW_MonthCalProc" | "OTW_UpDownProc" | "OTW_TrackbarProc" | "OTW_SysLinkProc" | "OTW_PagerProc" => 4,
        "OTW_UpDownBuddyProc" | "OTW_TooltipSubclassProc" => 6,
        _ => return None,
    })
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let value = match name {
        // (A 64-bit program's PROPSHEETHEADER and PROPSHEETPAGE whole: they
        // may be above 4 GiB, #2161.)
        "PropertySheetW" => property_sheet_at(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0), true),
        "PropertySheetA" | "PropertySheet" => property_sheet_at(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0), false),
        "CreatePropertySheetPageW" | "CreatePropertySheetPageA" | "CreatePropertySheetPage" => {
            // An HPROPSHEETPAGE is a copy of the PROPSHEETPAGE (OTW's,
            // below 4 GiB).
            let psp = crate::win32::x64::whole_arg(ctx, args, 0);
            let size = memory.read_u32_at(psp).unwrap_or(0).clamp(40, 160);
            let bytes = memory.read_bytes_at(psp, size as usize).unwrap_or_default();
            let copy = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
            let _ = memory.write_bytes(copy, &bytes);
            if name == "CreatePropertySheetPageW" {
                ctx.shared.borrow_mut().gui.unicode_pages.insert(copy);
            }
            copy
        }
        "DestroyPropertySheetPage" => {
            // (A page above 4 GiB is none of OTW's, which are its heap's
            // blocks below: left alone, FALSE, not the block at its low
            // half freed, Round 20 of #2028.)
            let page = crate::win32::x64::whole_arg(ctx, args, 0);
            let Ok(page) = u32::try_from(page) else { return Some(ApiOutcome::new(0, count)) };
            ctx.shared.borrow_mut().heap.free(page);
            1
        }
        "OTW_PropSheetProc" => sheet_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_TabProc" => tab_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_ListViewProc" => listview_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_HeaderProc" => crate::win32::header::header_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_LabelEditProc" => label_edit_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_DateTimeProc" => crate::win32::datetime::date_time_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_MonthCalProc" => crate::win32::monthcal::month_cal_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_UpDownProc" => crate::win32::updown::updown_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_TrackbarProc" => crate::win32::trackbar::trackbar_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_SysLinkProc" => crate::win32::syslink::syslink_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_PagerProc" => crate::win32::pager::pager_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_UpDownBuddyProc" => crate::win32::updown::buddy_proc(ctx, memory, args[0], args[1], args[2], args[3], args[5]),
        "OTW_TooltipSubclassProc" => crate::win32::tooltips::subclass_proc(ctx, memory, args[0], args[1], args[2], args[3], args[5]),
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// The common controls (#401): COMCTL32's functions by name (from any
/// DLL, as before) and by ordinal, and its window classes, registered
/// with the core.
pub struct CommonControls;

/// What `leaves` registers.
pub static DLL: CommonControls = CommonControls;

impl crate::win32::dlls::Dll for CommonControls {
    fn name(&self) -> &'static str {
        "comctl"
    }

    fn order(&self) -> u8 {
        90
    }

    // An image list's IImageList methods (#1865).
    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        entries.extend(crate::win32::commctrl::imagelist_com::entry_names().map(|name| ("COMCTL32.dll".to_owned(), name.to_owned())));
    }

    // The image list vtable is on the process's heap.
    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<crate::win32::commctrl::imagelist_com::ListObjects>();
        crate::win32::helpers::reset_for_process(shared);
    }

    // The memory functions, DPA, DSA, MRU lists, the drag image: in both
    // kinds of program with whole pointers (#2263).
    fn wide32_arg_count(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        crate::win32::helpers::count(dll, name).map(Some)
    }

    fn wide32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        crate::win32::helpers::count(dll, name)?;
        let wide: Vec<u64> = args.iter().map(|&arg| arg.into()).collect();
        Some(crate::win32::helpers::call(ctx, memory, dll, name, &wide))
    }

    fn arg_count64(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        crate::win32::helpers::count(dll, name).map(Some)
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        crate::win32::helpers::count(dll, name)?;
        Some(crate::win32::helpers::call(ctx, memory, dll, name, args))
    }

    // SHELL32's folder dialog, in both kinds of program (#2264).
    fn nt6_arg_count(&self, name: &str) -> Option<usize> {
        crate::win32::browsefolder::arg_count(name)
    }

    fn nt6_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
        crate::win32::browsefolder::call(ctx, memory, name, a)
    }

    fn nt6_for_32_bit(&self, name: &str) -> bool {
        crate::win32::browsefolder::arg_count(name).is_some()
    }

    fn dialog_command(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, id: u32, code: u32) -> bool {
        crate::win32::browsefolder::command(ctx, memory, dialog, id, code)
    }

    fn dialog_message(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, wparam: u64, lparam: u64) -> Option<u32> {
        crate::win32::browsefolder::message(ctx, memory, dialog, msg, wparam, lparam)
    }

    fn ordinal_arg_count(&self, dll: &str, ordinal: u16) -> crate::win32::dlls::Answer<usize> {
        crate::win32::commctrl::ordinal_name(dll, ordinal).map(|named| crate::win32::commctrl::arg_count(named).or_else(|| crate::win32::taskdialog::arg_count(named)))
    }

    fn ordinal_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, ordinal: u16, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        crate::win32::commctrl::ordinal_name(dll, ordinal).map(|named| match crate::win32::taskdialog::arg_count(named) {
            Some(_) => crate::win32::taskdialog::dispatch(ctx, memory, named, args),
            None => crate::win32::commctrl::dispatch(ctx, memory, named, args),
        })
    }

    fn named32_arg_count(&self, _dll: &str, name: &str) -> crate::win32::dlls::Answer<usize> {
        arg_count(name)
            .or_else(|| crate::win32::commctrl::arg_count(name))
            .or_else(|| crate::win32::taskdialog::arg_count(name))
            .or_else(|| crate::win32::flatsb::arg_count(name))
            .map(Some)
    }

    fn named32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, _dll: &str, name: &str, args: &[u32], _caller: u32) -> crate::win32::dlls::Answer<ApiOutcome> {
        // (A control's procedure the program calls itself, #2798.)
        if name.starts_with("OTW_") && args.len() >= 2 {
            crate::win32::user::note_control(ctx, name, args[0], args[1]);
        }
        if arg_count(name).is_some() {
            return Some(dispatch(ctx, memory, name, args));
        }
        if crate::win32::taskdialog::arg_count(name).is_some() {
            return Some(crate::win32::taskdialog::dispatch(ctx, memory, name, args));
        }
        if crate::win32::flatsb::arg_count(name).is_some() {
            return Some(crate::win32::flatsb::dispatch(ctx, memory, name, args));
        }
        crate::win32::commctrl::arg_count(name).is_some().then(|| crate::win32::commctrl::dispatch(ctx, memory, name, args))
    }

    fn window_proc(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_name: &str, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
        use crate::win32::{commctrl, rebar, treeview};
        Some(match proc_name {
            "OTW_PropSheetProc" => sheet_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_TaskDialogProc" => crate::win32::taskdialog::task_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_TabProc" => tab_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_ListViewProc" => listview_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_HeaderProc" => crate::win32::header::header_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_LabelEditProc" => label_edit_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_DateTimeProc" => crate::win32::datetime::date_time_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_MonthCalProc" => crate::win32::monthcal::month_cal_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_UpDownProc" => crate::win32::updown::updown_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_TrackbarProc" => crate::win32::trackbar::trackbar_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_SysLinkProc" => crate::win32::syslink::syslink_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_PagerProc" => crate::win32::pager::pager_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_TreeViewProc" => treeview::treeview_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_RebarProc" => rebar::rebar_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_TooltipProc" => crate::win32::tooltips::tooltip_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_SubclassProc" => commctrl::subclass_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_ToolbarProc" => commctrl::toolbar_proc(ctx, memory, hwnd, msg, wparam, lparam),
            "OTW_StatusProc" => commctrl::status_proc(ctx, memory, hwnd, msg, wparam, lparam),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod listview_high_tests;

#[cfg(test)]
mod propsheet_high_tests;
