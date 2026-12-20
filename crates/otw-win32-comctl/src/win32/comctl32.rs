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
    ApiContext, ApiOutcome, GuestMemory,
};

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

const PSH_PROPTITLE: u32 = 0x1;
/// No Apply button.
const PSH_NOAPPLYNOW: u32 = 0x80;
const PSH_PROPSHEETPAGE: u32 = 0x8;
const PSH_WIZARD: u32 = 0x20;
const PSH_USEPSTARTPAGE: u32 = 0x40;
const PSH_HASHELP: u32 = 0x200;
const PSH_USECALLBACK: u32 = 0x100;
const PSH_MODELESS: u32 = 0x400;
const PSH_WIZARD97: u32 = 0x0100_0000;
const PSH_WIZARD_LITE: u32 = 0x0040_0000;
const PSH_AEROWIZARD: u32 = 0x4000;

const PSP_DLGINDIRECT: u32 = 0x1;
/// The page's tab shows an icon (#766): PSP_USEHICON's hIcon, or
/// PSP_USEICONID's pszIcon, an icon resource of the page's module.
const PSP_USEHICON: u32 = 0x2;
const PSP_USEICONID: u32 = 0x4;
/// The page's tab is titled by pszTitle (a string or a string resource's
/// id), not by its template's caption.
const PSP_USETITLE: u32 = 0x8;
const PSP_USECALLBACK: u32 = 0x80;

const PSN_SETACTIVE: u32 = -200i32 as u32;
const PSN_KILLACTIVE: u32 = -201i32 as u32;
const PSN_APPLY: u32 = -202i32 as u32;
const PSN_RESET: u32 = -203i32 as u32;
const PSN_WIZBACK: u32 = -206i32 as u32;
const PSN_WIZNEXT: u32 = -207i32 as u32;
const PSN_WIZFINISH: u32 = -208i32 as u32;
const PSN_QUERYCANCEL: u32 = -209i32 as u32;
/// A page's answers to PSN_APPLY: PSNRET_INVALID (go to the page) and
/// PSNRET_INVALID_NOCHANGEPAGE (stay); either stops the sheet closing.
const PSNRET_INVALID: u32 = 1;

const TCN_SELCHANGE: u32 = -551i32 as u32;
const TCN_SELCHANGING: u32 = -552i32 as u32;

const ID_BACK: u32 = 0x3023;
const ID_NEXT: u32 = 0x3024;
const ID_FINISH: u32 = 0x3025;
const ID_APPLY: u32 = 0x3021;
const ID_LINE: u32 = 0x3026;
/// The sheet's tab control (hidden in wizards), which MFC looks up.
const ID_TABS: u32 = 0x3020;
const IDOK: u32 = 1;
const IDCANCEL: u32 = 2;
const IDHELP: u32 = 9;

const WM_INITDIALOG: u32 = 0x0110;
const WM_COMMAND: u32 = 0x0111;
const WM_NOTIFY: u32 = 0x004E;
const WM_DESTROY: u32 = 0x0002;

/// A page of a sheet.
#[derive(Clone, Debug)]
pub struct Page {
    /// The page as the program named it: its HPROPSHEETPAGE, or its
    /// PROPSHEETPAGE in the header's array (PSM_SETCURSEL,
    /// PSM_REMOVEPAGE and PSM_INDEXTOPAGE name pages by it).
    handle: u32,
    /// The sheet's copy of the page's PROPSHEETPAGE (passed to the page).
    psp: u32,
    /// Its tab's title (#732): PSP_USETITLE's pszTitle, else its
    /// template's caption; UTF-16, a W program's whole.
    title: Vec<u16>,
    /// Its tab's icon (#766), small (SM_CXSMICON): PSP_USEHICON's or
    /// PSP_USEICONID's.
    icon: Option<crate::win32::icon::IconImage>,
    template: u32,
    dlg_proc: u32,
    /// Resource id of the page's template (for PSN_WIZNEXT jumps).
    resource_id: u32,
    hwnd: u32,
}

/// The state of an open property sheet.
#[derive(Clone, Debug)]
pub struct Sheet {
    wizard: bool,
    wide: bool,
    instance: u32,
    pages: Vec<Page>,
    current: usize,
    /// Where pages go, in dialog units.
    page_x: i32,
    page_y: i32,
    /// Where pages go in the frame's client area, in pixels: inside the
    /// tab control's display area (#732), or where the wizard's are.
    page_at: (i32, i32),
    /// The tab control showing a tab a page (0: none yet; a wizard's has
    /// no tabs).
    tabs: u32,
    /// The pages that sent PSM_CHANGED since the last apply: Apply is
    /// enabled while there are some.
    changed: Vec<u32>,
    /// The image list of the pages' icons given to the tab control
    /// (#766; 0: no page has one yet).
    images: u32,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PropertySheetW" | "PropertySheetA" | "PropertySheet" | "CreatePropertySheetPageW"
        | "CreatePropertySheetPageA" | "CreatePropertySheetPage" | "DestroyPropertySheetPage" => 1,
        "OTW_PropSheetProc" | "OTW_TabProc" | "OTW_ListViewProc" | "OTW_HeaderProc" | "OTW_LabelEditProc" | "OTW_DateTimeProc" | "OTW_MonthCalProc" | "OTW_UpDownProc" | "OTW_TrackbarProc" | "OTW_SysLinkProc" => 4,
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
        "PropertySheetW" => property_sheet(ctx, memory, args[0], true),
        "PropertySheetA" | "PropertySheet" => property_sheet(ctx, memory, args[0], false),
        "CreatePropertySheetPageW" | "CreatePropertySheetPageA" | "CreatePropertySheetPage" => {
            // An HPROPSHEETPAGE is a copy of the PROPSHEETPAGE.
            let size = memory.read_u32(args[0]).unwrap_or(0).clamp(40, 160);
            let bytes = memory.read_bytes(args[0], size as usize).unwrap_or_default();
            let copy = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
            let _ = memory.write_bytes(copy, &bytes);
            if name == "CreatePropertySheetPageW" {
                ctx.shared.borrow_mut().gui.unicode_pages.insert(copy);
            }
            copy
        }
        "DestroyPropertySheetPage" => {
            ctx.shared.borrow_mut().heap.free(args[0]);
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
        "OTW_UpDownBuddyProc" => crate::win32::updown::buddy_proc(ctx, memory, args[0], args[1], args[2], args[3], args[5]),
        "OTW_TooltipSubclassProc" => crate::win32::tooltips::subclass_proc(ctx, memory, args[0], args[1], args[2], args[3], args[5]),
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

fn rd(memory: &mut dyn GuestMemory, va: u32) -> u32 {
    memory.read_u32(va).unwrap_or(0)
}

/// Offset of field `index` of a PROPSHEETHEADER or PROPSHEETPAGE: two
/// 32-bit fields (size, flags), then pointer-sized ones, except the
/// header's page count (field 6), a 32-bit value.
fn sheet_field(ctx: &ApiContext, index: u32, header: bool) -> u32 {
    if !ctx.shared.borrow().x64 {
        return index * 4;
    }
    match index {
        0 | 1 => index * 4,
        6 if header => 40,
        _ => 8 * (index - 1),
    }
}

fn psp_field(ctx: &ApiContext, index: u32) -> u32 {
    sheet_field(ctx, index, false)
}

fn psh_field(ctx: &ApiContext, index: u32) -> u32 {
    sheet_field(ctx, index, true)
}

/// A string argument of an A or W function or message as UTF-16: a W
/// program's whole, an A one's through the code page (#717).
fn text(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<u16> {
    if va < 0x10000 {
        return Vec::new();
    }
    if wide {
        unicode::read_wstr(memory, va)
    } else {
        unicode::ansi_to_wide(&crate::win32::read_cstr(memory, va))
    }
}

/// A Rust string as UTF-16.
pub(crate) fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// A page's tab title (#732): with PSP_USETITLE its pszTitle, a string
/// (A or W) or a string resource's id in its module; else its template's
/// caption, kept whole (#677).
fn page_title(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, instance: u32, title_va: u32, template: Option<&DialogTemplate>, wide: bool) -> Vec<u16> {
    if flags & PSP_USETITLE != 0 {
        if title_va >= 0x10000 {
            return text(memory, title_va, wide);
        }
        if title_va != 0 {
            let module = if instance != 0 { instance } else { ctx.image_base };
            return user::resource_string_units(memory, module, title_va).unwrap_or_default();
        }
        return Vec::new();
    }
    match template {
        Some(t) if !t.title_wide.is_empty() => t.title_wide.clone(),
        Some(t) => unicode::ansi_to_wide(&t.title),
        None => Vec::new(),
    }
}

/// Build a page from a PROPSHEETPAGE in guest memory.
fn load_page(ctx: &ApiContext, memory: &mut dyn GuestMemory, psp: u32, wide: bool) -> Option<Page> {
    let size = rd(memory, psp).clamp(40, 160);
    let bytes = memory.read_bytes(psp, size as usize)?;
    let copy = ctx.shared.borrow_mut().heap.alloc(size)?;
    let _ = memory.write_bytes(copy, &bytes);
    let flags = rd(memory, copy + psp_field(ctx, 1));
    let instance = rd(memory, copy + psp_field(ctx, 2));
    let name = rd(memory, copy + psp_field(ctx, 3));
    let (template, resource_id) = if flags & PSP_DLGINDIRECT != 0 {
        (name, 0)
    } else {
        let resource = if name < 0x10000 {
            ResName::Id(name)
        } else {
            ResName::Name(String::from_utf16_lossy(&text(memory, name, wide)).to_ascii_uppercase())
        };
        let (va, _) = user::find_resource_any(ctx, memory, instance, &ResName::Id(5), &resource)?;
        (va, if name < 0x10000 { name } else { 0 })
    };
    // Code above 4 GiB is kept as a thunk (#280).
    let dlg_proc = crate::win32::x64::read_code(ctx, memory, copy + psp_field(ctx, 6));
    if wide {
        unicode::mark_unicode(ctx, dlg_proc);
    }
    let parsed = controls::parse_template(memory, template);
    let title_va = rd(memory, copy + psp_field(ctx, 5));
    let title = page_title(ctx, memory, flags, instance, title_va, parsed.as_ref(), wide);
    let icon_va = rd(memory, copy + psp_field(ctx, 4));
    let icon = page_icon(ctx, memory, flags, instance, icon_va, wide);
    Some(Page { handle: psp, psp: copy, title, icon, template, dlg_proc, resource_id, hwnd: 0 })
}

/// The small icon of a page's tab (#766), as Wine's
/// PROPSHEET_CollectPageInfo: PSP_USEHICON's hIcon, or PSP_USEICONID's
/// pszIcon (an icon resource's id or name) loaded from the page's module
/// at SM_CXSMICON; None without either, or when there is no such icon.
fn page_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, instance: u32, icon: u32, wide: bool) -> Option<crate::win32::icon::IconImage> {
    const SMALL: i32 = 16;
    if flags & PSP_USEHICON != 0 {
        return crate::win32::icon::icon_image(ctx, icon, SMALL);
    }
    if flags & PSP_USEICONID == 0 || icon == 0 {
        return None;
    }
    let name = if icon < 0x10000 { ResName::Id(icon) } else { ResName::Name(String::from_utf16_lossy(&text(memory, icon, wide)).to_ascii_uppercase()) };
    let module = if instance != 0 { instance } else { ctx.image_base };
    crate::win32::icon::load(ctx, memory, module, &name, SMALL)
}

/// Give the sheet's tab control the pages' icons (#766): an image list of
/// small icons, one for each page that has one in page order, and each
/// such page's tab its image (TCITEM.iImage); the others none. Nothing
/// while no page has an icon.
fn set_tab_icons(ctx: &ApiContext, sheet_hwnd: u32) {
    let Some((tabs, icons, images)) = with_sheet(ctx, sheet_hwnd, |s| (s.tabs, s.pages.iter().map(|p| p.icon.clone()).collect::<Vec<_>>(), s.images)) else {
        return;
    };
    if tabs == 0 || images == 0 && icons.iter().all(Option::is_none) {
        return;
    }
    let images = if images != 0 {
        images
    } else {
        // ImageList_Create(SM_CXSMICON, SM_CYSMICON, ILC_COLOR, 1, 1).
        let list = crate::win32::commctrl::add_image_list(ctx, crate::win32::commctrl::ImageList::new(16, 16, 0, 1, 1));
        with_sheet(ctx, sheet_hwnd, |s| s.images = list);
        list
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(list) = shared.ext.get_mut::<crate::win32::commctrl::ImageLists>().get_mut(&images) {
            list.clear();
            list.push(icons.iter().flatten().cloned().collect());
        }
    }
    let mut next = 0;
    let indices: Vec<i32> = icons
        .iter()
        .map(|icon| match icon {
            Some(_) => {
                next += 1;
                next - 1
            }
            None => -1,
        })
        .collect();
    crate::win32::tabs::set_images(ctx, tabs, images, &indices);
}

/// A DLGTEMPLATE for the sheet frame (so the program's sheet callback can
/// see and adjust it), in guest memory.
fn frame_template(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: &DialogTemplate) -> u32 {
    let mut bytes = Vec::new();
    let push16 = |bytes: &mut Vec<u8>, value: u16| bytes.extend_from_slice(&value.to_le_bytes());
    let push_text = |bytes: &mut Vec<u8>, text: &[u8]| {
        for &byte in text {
            bytes.extend_from_slice(&(byte as u16).to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
    };
    bytes.extend_from_slice(&frame.style.to_le_bytes());
    bytes.extend_from_slice(&frame.ex_style.to_le_bytes());
    push16(&mut bytes, frame.items.len() as u16);
    for value in [frame.x, frame.y, frame.cx, frame.cy] {
        push16(&mut bytes, value as i16 as u16);
    }
    push16(&mut bytes, 0); // menu
    push16(&mut bytes, 0); // class
    if frame.title_wide.is_empty() {
        push_text(&mut bytes, &frame.title);
    } else {
        for &unit in &frame.title_wide {
            push16(&mut bytes, unit);
        }
        push16(&mut bytes, 0);
    }
    if let Some(font) = &frame.font {
        push16(&mut bytes, font.point_size);
        push_text(&mut bytes, &font.face);
    }
    for item in &frame.items {
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        bytes.extend_from_slice(&item.style.to_le_bytes());
        bytes.extend_from_slice(&item.ex_style.to_le_bytes());
        for value in [item.x, item.y, item.cx, item.cy] {
            push16(&mut bytes, value as i16 as u16);
        }
        push16(&mut bytes, item.id as u16);
        if item.class == "Static" || item.class == "Button" {
            push16(&mut bytes, 0xFFFF);
            push16(&mut bytes, if item.class == "Static" { 0x82 } else { 0x80 });
        } else {
            push_text(&mut bytes, item.class.as_bytes());
        }
        push_text(&mut bytes, &item.title);
        push16(&mut bytes, 0);
    }
    let block = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap_or(0);
    let _ = memory.write_bytes(block, &bytes);
    block
}

/// A property sheet frame's font and the DS_SETFONT (and DS_FIXEDSYS)
/// style bits naming it: its first page's, so that the frame's dialog
/// units are its pages' (#510): a page with no font (no DS_SETFONT) is
/// laid out in the system font's base units (8 x 16, #545) and so is its
/// frame then. With no page template to read, MS Sans Serif 8.
fn frame_font(first_page: Option<&DialogTemplate>) -> (u32, Option<TemplateFont>) {
    match first_page {
        Some(page) => match &page.font {
            Some(font) => (page.style & controls::DS_SHELLFONT, Some(font.clone())),
            None => (0, None),
        },
        None => (controls::DS_SETFONT, Some(TemplateFont { point_size: 8, weight: 0, italic: false, charset: 1, face: b"MS Sans Serif".to_vec() })),
    }
}

/// `PropertySheet(PROPSHEETHEADER*)`: run a modal sheet, returning 1 when
/// it was finished (or OK'd) and 0 when cancelled; a modeless sheet returns
/// its window.
/// PROPSHEETHEADER's PSH_RTLREADING.
const PSH_RTLREADING: u32 = 0x800;

/// A property sheet's extended style: WS_EX_CONTROLPARENT, and with
/// PSH_RTLREADING WS_EX_RTLREADING. That flag does not mirror the sheet:
/// on Windows Server 2022 and 2025 the sheet gets WS_EX_RTLREADING and
/// nothing else changes, its buttons, tabs and pages where they were;
/// PSP_RTLREADING changes no window style; only a page whose template is
/// WS_EX_LAYOUTRTL is mirrored, and SetProcessDefaultLayout(LAYOUT_RTL)
/// does not mirror a sheet (#822, run 50310332519 of the MIRROR guest).
fn sheet_ex_style(flags: u32) -> u32 {
    0x0001_0000 | if flags & PSH_RTLREADING != 0 { 0x2000 } else { 0 }
}

fn property_sheet(ctx: &ApiContext, memory: &mut dyn GuestMemory, header: u32, wide: bool) -> u32 {
    let flags = rd(memory, header + psh_field(ctx, 1));
    let parent = rd(memory, header + psh_field(ctx, 2));
    let instance = rd(memory, header + psh_field(ctx, 3));
    let caption_va = rd(memory, header + psh_field(ctx, 5));
    // (A resource string's id below 0x10000: none.)
    let mut caption = text(memory, caption_va, wide);
    if flags & PSH_PROPTITLE != 0 {
        caption = [units("Properties for "), caption].concat();
    }
    let count = rd(memory, header + psh_field(ctx, 6)).min(64);
    let start = rd(memory, header + psh_field(ctx, 7));
    let pages_va = rd(memory, header + psh_field(ctx, 8));
    let callback = if flags & PSH_USECALLBACK != 0 { crate::win32::x64::read_code(ctx, memory, header + psh_field(ctx, 9)) } else { 0 };
    let wizard = flags & (PSH_WIZARD | PSH_WIZARD97 | PSH_WIZARD_LITE | PSH_AEROWIZARD) != 0;

    let mut pages = Vec::new();
    let mut cursor = pages_va;
    for _ in 0..count {
        let psp = if flags & PSH_PROPSHEETPAGE != 0 {
            let psp = cursor;
            cursor += rd(memory, psp).max(40);
            psp
        } else {
            let handle = rd(memory, cursor);
            cursor += if ctx.shared.borrow().x64 { 8 } else { 4 };
            handle
        };
        let page_wide = wide || ctx.shared.borrow().gui.unicode_pages.contains(&psp);
        match load_page(ctx, memory, psp, page_wide) {
            Some(page) => pages.push(page),
            None => eprintln!("[comctl32] property sheet page {psp:#x} has no template"),
        }
    }
    if pages.is_empty() {
        return u32::MAX;
    }
    let start = if flags & PSH_USEPSTARTPAGE != 0 { 0 } else { (start as usize).min(pages.len() - 1) };

    // The frame: pages at (7, 7), the buttons below them.
    let (max_cx, max_cy) = pages.iter().fold((212, 188), |(cx, cy), page| {
        match controls::parse_template(memory, page.template) {
            Some(template) => (cx.max(template.cx), cy.max(template.cy)),
            None => (cx, cy),
        }
    });
    let (page_x, page_y) = (7, 7);
    let width = max_cx + 14;
    let buttons_y = page_y + max_cy + 11;
    let height = buttons_y + 14 + 7;
    let no_apply = flags & PSH_NOAPPLYNOW != 0;
    let button = |id: u32, x: i32, label: &[u8], visible: bool| TemplateItem {
        // WS_CHILD | WS_VISIBLE | WS_TABSTOP, BS_DEFPUSHBUTTON for Next/OK.
        style: {
            let mut style = 0x5001_0000;
            if id == ID_NEXT || id == IDOK {
                style |= 1;
            }
            if !visible {
                style &= !0x1000_0000;
            }
            // Apply stays disabled until a page sends PSM_CHANGED.
            if id == ID_APPLY {
                style |= 0x0800_0000;
            }
            style
        },
        ex_style: 0,
        x,
        y: buttons_y,
        cx: 50,
        cy: 14,
        id,
        class: "Button".into(),
        title: label.to_vec(),
        title_wide: Vec::new(),
        extra_va: 0,
    };
    let cancel_x = width - 7 - 50;
    // (The tab control is TCS_MULTILINE, as Windows' sheets' is: its tabs
    // are never scrolled with an up-down, #917.)
    let mut items = vec![TemplateItem {
        style: 0x4000_0000 | 0x200 | if wizard { 0 } else { 0x1000_0000 },
        ex_style: 0,
        x: page_x,
        y: page_y,
        cx: max_cx,
        cy: max_cy,
        id: ID_TABS,
        class: "SysTabControl32".into(),
        title: Vec::new(),
        title_wide: Vec::new(),
        extra_va: 0,
    }];
    if wizard {
        let next_x = cancel_x - 7 - 50;
        let back_x = next_x - 50;
        items.push(TemplateItem {
            style: 0x5000_0010, // SS_ETCHEDHORZ
            ex_style: 0,
            x: 7,
            y: buttons_y - 7,
            cx: width - 14,
            cy: 1,
            id: ID_LINE,
            class: "Static".into(),
            title: Vec::new(),
            title_wide: Vec::new(),
            extra_va: 0,
        });
        items.push(button(ID_BACK, back_x, b"< &Back", true));
        items.push(button(ID_NEXT, next_x, b"&Next >", true));
        items.push(button(ID_FINISH, next_x, b"Finish", false));
        items.push(button(IDCANCEL, cancel_x, b"Cancel", true));
    } else {
        let apply_x = cancel_x;
        let cancel_x = apply_x - 6 - 50;
        let ok_x = cancel_x - 6 - 50;
        items.push(button(IDOK, ok_x, b"OK", true));
        items.push(button(IDCANCEL, cancel_x, b"Cancel", true));
        items.push(button(ID_APPLY, apply_x, b"&Apply", !no_apply));
    }
    if flags & PSH_HASHELP != 0 {
        items.push(button(IDHELP, 7, b"&Help", true));
    }
    let (font_style, font) = frame_font(controls::parse_template(memory, pages[0].template).as_ref());
    let mut frame = DialogTemplate {
        // WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME | DS_3DLOOK | DS_CENTER, DS_SETFONT
        // (and the page's DS_FIXEDSYS).
        style: 0x80C8_0000 | 0x80 | 0x4 | 0x800 | font_style,
        // WS_EX_CONTROLPARENT, and WS_EX_RTLREADING with PSH_RTLREADING.
        ex_style: sheet_ex_style(flags),
        x: 0,
        y: 0,
        cx: width,
        cy: height,
        class: None,
        // The caption as given (#717): a W program's whole.
        title: unicode::wide_to_ansi(&caption),
        title_wide: caption,
        font,
        items,
    };
    if callback != 0 {
        // PSCB_PRECREATE: the program may adjust the frame's template.
        let template = frame_template(ctx, memory, &frame);
        memory.call_guest(callback, &[0, 2, template]);
        if let Some(adjusted) = controls::parse_template(memory, template) {
            frame.style = adjusted.style;
            frame.ex_style = adjusted.ex_style;
        }
        ctx.shared.borrow_mut().heap.free(template);
    }
    let modeless = flags & PSH_MODELESS != 0;
    frame.style &= !0x1000_0000; // shown once the first page is ready
    let proc_va = ctx.builtin_proc("OTW_PropSheetProc");
    let sheet = Sheet { wizard, wide, instance, pages, current: usize::MAX, page_x, page_y, page_at: (0, 0), tabs: 0, changed: Vec::new(), images: 0 };
    // The sheet is registered before WM_INITDIALOG reaches its procedure.
    ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.insert(0, sheet);
    let hwnd = controls::create_dialog_from(ctx, memory, instance, &frame, parent, proc_va, 0);
    let sheet = ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.remove(&0);
    let Some(sheet) = sheet else {
        return u32::MAX;
    };
    if hwnd == 0 {
        return u32::MAX;
    }
    ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.insert(hwnd, sheet);
    lay_out_tabs(ctx, memory, hwnd, (max_cx, max_cy));
    if callback != 0 {
        // PSCB_INITIALIZED
        memory.call_guest(callback, &[hwnd, 1, 0]);
    }
    activate(ctx, memory, hwnd, start, true);
    user::show_window(ctx, memory, hwnd, 5);
    if modeless {
        return hwnd;
    }
    let result = controls::run_modal_for(ctx, memory, hwnd, parent);
    let sheet = ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.remove(&hwnd);
    if let Some(sheet) = sheet {
        // ImageList_Destroy of the pages' icons (Wine's PROPSHEET_CleanUp).
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().remove(&sheet.images);
    }
    result
}

/// Put a tab a page in the sheet's tab control, titled by the page
/// (#732), and lay the frame out round it as Windows does: the tab
/// control as large as the largest page and its tabs and borders
/// (TCM_ADJUSTRECT), the pages in its display area, the buttons below it,
/// the frame grown to hold it. A wizard shows no tabs: its tab control
/// stays hidden and its pages go where it is.
fn lay_out_tabs(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, (page_cx, page_cy): (i32, i32)) {
    let Some(sheet) = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&sheet_hwnd).cloned() else {
        return;
    };
    let tabs = controls::dialog_item_of(ctx, sheet_hwnd, ID_TABS);
    let (units, tab_at, frame) = {
        let shared = ctx.shared.borrow();
        let units = controls::dialog_base_units(&shared, sheet_hwnd);
        let tab_at = shared.gui.window(tabs).map(|w| (w.x, w.y));
        let frame = shared.gui.window(sheet_hwnd).map(|w| (w.x, w.y, w.width, w.height));
        (units, tab_at, frame)
    };
    let tab_at = tab_at.unwrap_or_else(|| controls::map_dialog_units(sheet.page_x, sheet.page_y, units));
    if tabs != 0 {
        // A wizard's hidden tab control has them too: MFC counts and
        // finds the pages by it (TCM_GETITEMCOUNT, TCM_GETCURSEL).
        for (index, page) in sheet.pages.iter().enumerate() {
            crate::win32::tabs::insert_tab(ctx, tabs, index, page.title.clone());
        }
    }
    if sheet.wizard || tabs == 0 {
        with_sheet(ctx, sheet_hwnd, |s| {
            s.page_at = tab_at;
            s.tabs = tabs;
        });
        return;
    }
    // The pages' icons before the tabs are measured: an image widens its
    // tab (#766).
    with_sheet(ctx, sheet_hwnd, |s| s.tabs = tabs);
    set_tab_icons(ctx, sheet_hwnd);
    let (page_w, page_h) = controls::map_dialog_units(page_cx, page_cy, units);
    let (left, top, right, bottom) = crate::win32::tabs::frame_insets(ctx, tabs);
    // SWP_NOZORDER | SWP_NOACTIVATE.
    let flags = 0x4 | 0x10;
    user::set_window_pos(ctx, memory, tabs, 0, tab_at.0, tab_at.1, page_w + left + right, page_h + top + bottom, flags);
    // The buttons below the tab control, those right of it moved with
    // its right edge.
    let (grow_x, grow_y) = (left + right, top + bottom);
    let buttons: Vec<(u32, i32, i32)> = ctx
        .shared
        .borrow()
        .gui
        .windows
        .iter()
        .filter(|w| w.parent == sheet_hwnd && w.hwnd != tabs && w.y > tab_at.1)
        .map(|w| (w.hwnd, w.x, w.y))
        .collect();
    for (button, x, y) in buttons {
        let x = if x > tab_at.0 { x + grow_x } else { x };
        user::set_window_pos(ctx, memory, button, 0, x, y + grow_y, 0, 0, flags | 0x1);
    }
    if let Some((x, y, width, height)) = frame {
        user::set_window_pos(ctx, memory, sheet_hwnd, 0, x - grow_x / 2, y - grow_y / 2, width + grow_x, height + grow_y, flags);
    }
    with_sheet(ctx, sheet_hwnd, |s| {
        s.page_at = (tab_at.0 + left, tab_at.1 + top);
        s.tabs = tabs;
    });
}

fn with_sheet<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Sheet) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.get_mut(&hwnd).map(f)
}

/// Send a PSN_* notification to a page; returns its DWL_MSGRESULT.
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet: u32, page: u32, code: u32) -> u32 {
    notify_with(ctx, memory, sheet, page, code, 0)
}

/// `notify` with PSHNOTIFY's lParam (PSN_APPLY's: TRUE for OK).
fn notify_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet: u32, page: u32, code: u32, lparam: u32) -> u32 {
    if page == 0 {
        return 0;
    }
    // PSHNOTIFY (header, lParam) in the process's layout.
    let block = ctx.shared.borrow_mut().heap.alloc(32).unwrap_or(0);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::PSHNOTIFY, block);
    for (index, value) in [sheet, 0, code, lparam].into_iter().enumerate() {
        view.set(memory, index, value);
    }
    controls::set_msg_result(ctx, page, 0);
    user::send(ctx, memory, page, WM_NOTIFY, 0, block);
    ctx.shared.borrow_mut().heap.free(block);
    controls::msg_result(ctx, page)
}

/// Make page `index` current: create it if needed, hide the old one.
fn activate(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, index: usize, forward: bool) {
    let Some(sheet) = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&sheet_hwnd).cloned() else {
        return;
    };
    let mut index = index;
    for _ in 0..sheet.pages.len() {
        let Some(page) = sheet.pages.get(index).cloned() else {
            return;
        };
        // The page is already the current one (the tab control reports it:
        // MFC's GetActiveIndex is its TCM_GETCURSEL) while it is created
        // and while it decides whether to show.
        let previous_index = sheet.current;
        let set_current = |index: usize| {
            with_sheet(ctx, sheet_hwnd, |sheet| sheet.current = index);
            if sheet.tabs != 0 {
                crate::win32::tabs::select_tab(ctx, sheet.tabs, index);
            }
        };
        set_current(index);
        let hwnd = if page.hwnd != 0 { page.hwnd } else { create_page(ctx, memory, sheet_hwnd, &sheet, index) };
        if hwnd == 0 {
            set_current(previous_index);
            return;
        }
        // PSN_SETACTIVE: 0 accepts, -1 skips the page, another value is the
        // resource id of the page to show instead.
        let answer = notify(ctx, memory, sheet_hwnd, hwnd, PSN_SETACTIVE) as i32;
        if answer != 0 {
            set_current(previous_index);
        }
        if answer == -1 {
            let next = if forward { index + 1 } else { index.wrapping_sub(1) };
            if next >= sheet.pages.len() {
                return;
            }
            index = next;
            continue;
        }
        if answer > 0 {
            if let Some(target) = sheet.pages.iter().position(|p| p.resource_id == answer as u32) {
                if target != index {
                    index = target;
                    continue;
                }
            }
        }
        let previous = sheet.pages.get(sheet.current).map(|p| p.hwnd).filter(|&h| h != 0 && h != hwnd);
        if let Some(previous) = previous {
            user::show_window(ctx, memory, previous, 0);
        }
        set_current(index);
        user::show_window(ctx, memory, hwnd, 5);
        if let Some(first) = controls::first_tab_stop(ctx, hwnd) {
            user::set_focus(ctx, memory, first);
        }
        return;
    }
}

fn create_page(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, sheet: &Sheet, index: usize) -> u32 {
    let page = &sheet.pages[index];
    let flags = rd(memory, page.psp + psp_field(ctx, 1));
    if flags & PSP_USECALLBACK != 0 {
        // PSPCB_CREATE: MFC hooks the page's window creation here.
        let callback = crate::win32::x64::read_code(ctx, memory, page.psp + psp_field(ctx, 8));
        if callback != 0 && memory.call_guest(callback, &[0, 2, page.psp]) == Some(0) {
            return 0;
        }
    }
    let Some(mut template) = controls::parse_template(memory, page.template) else {
        return 0;
    };
    // A page is a hidden child control-dialog in the sheet's page area.
    // (WS_POPUP, WS_CAPTION, WS_SYSMENU, WS_THICKFRAME, DS_MODALFRAME, DS_CENTER off;
    // WS_CHILD, DS_CONTROL, DS_3DLOOK on.)
    template.style = (template.style & !(0x8000_0000 | 0x00C0_0000 | 0x0008_0000 | 0x0004_0000 | 0x80 | 0x800 | 0x1000_0000))
        | 0x4000_0000
        | 0x400
        | 0x4;
    template.ex_style |= 0x0001_0000; // WS_EX_CONTROLPARENT
    template.x = sheet.page_x;
    template.y = sheet.page_y;
    let instance = rd(memory, page.psp + psp_field(ctx, 2));
    let instance = if instance != 0 { instance } else { sheet.instance };
    let hwnd = controls::create_dialog_from(ctx, memory, instance, &template, sheet_hwnd, page.dlg_proc, page.psp);
    if hwnd != 0 && sheet.page_at != (0, 0) {
        // In the tab control's display area (SWP_NOSIZE | SWP_NOZORDER |
        // SWP_NOACTIVATE).
        user::set_window_pos(ctx, memory, hwnd, 0, sheet.page_at.0, sheet.page_at.1, 0, 0, 0x1 | 0x4 | 0x10);
    }
    with_sheet(ctx, sheet_hwnd, |sheet| sheet.pages[index].hwnd = hwnd);
    hwnd
}

fn current_page(ctx: &ApiContext, sheet_hwnd: u32) -> (usize, u32) {
    ctx.shared
        .borrow()
        .gui
        .ext
        .get::<Controls>()
        .property_sheets
        .get(&sheet_hwnd)
        .and_then(|sheet| sheet.pages.get(sheet.current).map(|page| (sheet.current, page.hwnd)))
        .unwrap_or((0, 0))
}

fn end(ctx: &ApiContext, _memory: &mut dyn GuestMemory, sheet_hwnd: u32, result: u32) {
    controls::end_dialog_with(ctx, sheet_hwnd, result);
}

/// The buttons, by PSBTN_* index: Back, Next, Finish, OK, Apply, Cancel.
fn press(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, button: u32) {
    let (index, page) = current_page(ctx, sheet_hwnd);
    let Some(sheet) = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&sheet_hwnd).cloned() else {
        return;
    };
    let target_of = |answer: u32, default: usize| -> Option<usize> {
        match answer as i32 {
            -1 => None,
            0 => Some(default),
            id => sheet.pages.iter().position(|p| p.resource_id == id as u32),
        }
    };
    match button {
        0 => {
            // Back
            if let Some(target) = target_of(notify(ctx, memory, sheet_hwnd, page, PSN_WIZBACK), index.wrapping_sub(1)) {
                if target < sheet.pages.len() {
                    activate(ctx, memory, sheet_hwnd, target, false);
                }
            }
        }
        1 => {
            // Next
            if let Some(target) = target_of(notify(ctx, memory, sheet_hwnd, page, PSN_WIZNEXT), index + 1) {
                if target < sheet.pages.len() {
                    activate(ctx, memory, sheet_hwnd, target, true);
                }
            }
        }
        2 => {
            // Finish
            if notify(ctx, memory, sheet_hwnd, page, PSN_WIZFINISH) == 0 {
                end(ctx, memory, sheet_hwnd, 1);
            }
        }
        3 | 4 => {
            // OK, Apply
            if notify(ctx, memory, sheet_hwnd, page, PSN_KILLACTIVE) != 0 {
                return;
            }
            // PSHNOTIFY's lParam: TRUE when OK was pressed.
            for (at, page) in sheet.pages.iter().enumerate().filter(|(_, p)| p.hwnd != 0) {
                let answer = notify_with(ctx, memory, sheet_hwnd, page.hwnd, PSN_APPLY, u32::from(button == 3));
                if answer != 0 {
                    // PSNRET_INVALID: that page is shown.
                    if answer == PSNRET_INVALID && at != index {
                        activate(ctx, memory, sheet_hwnd, at, true);
                    }
                    return;
                }
            }
            // Applied: nothing is changed now, Apply is disabled.
            with_sheet(ctx, sheet_hwnd, |s| s.changed.clear());
            set_apply(ctx, memory, sheet_hwnd, false);
            if button == 3 {
                end(ctx, memory, sheet_hwnd, 1);
            }
        }
        _ => {
            // Cancel
            if notify(ctx, memory, sheet_hwnd, page, PSN_QUERYCANCEL) != 0 {
                return;
            }
            for page in sheet.pages.iter().filter(|p| p.hwnd != 0) {
                notify(ctx, memory, sheet_hwnd, page.hwnd, PSN_RESET);
            }
            end(ctx, memory, sheet_hwnd, 0);
        }
    }
}

fn set_button(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, id: u32, visible: bool, enabled: bool) {
    let item = controls::dialog_item_of(ctx, sheet_hwnd, id);
    if item != 0 {
        user::show_window(ctx, memory, item, if visible { 5 } else { 0 });
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(item) {
            window.disabled = !enabled;
        }
        user::invalidate(&mut ctx.shared.borrow_mut().gui, item, None, true, true);
        ctx.shared.borrow_mut().gui.mark_dirty();
    }
}

/// Enable or disable Apply, where it is shown.
fn set_apply(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, enabled: bool) {
    let item = controls::dialog_item_of(ctx, sheet_hwnd, ID_APPLY);
    let visible = ctx.shared.borrow().gui.window(item).is_some_and(|w| w.visible);
    if item != 0 {
        set_button(ctx, memory, sheet_hwnd, ID_APPLY, visible, enabled);
    }
}

/// Whether the current page lets the sheet leave it: PSN_KILLACTIVE,
/// which a page refuses (with its data invalid) by answering TRUE.
fn can_leave(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32) -> bool {
    let (_, page) = current_page(ctx, sheet_hwnd);
    notify(ctx, memory, sheet_hwnd, page, PSN_KILLACTIVE) == 0
}

/// Select page `index` as a program or the user does (PSM_SETCURSEL, a
/// tab clicked, Ctrl+Tab): the current page is asked to let go
/// (PSN_KILLACTIVE), then the new one is activated (PSN_SETACTIVE). The
/// tab control follows the page shown. Returns whether it was selected.
fn select_page(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, index: usize) -> bool {
    let (current, page) = current_page(ctx, sheet_hwnd);
    let count = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&sheet_hwnd).map(|s| s.pages.len()).unwrap_or(0);
    if index >= count {
        return false;
    }
    if page != 0 && current != index && !can_leave(ctx, memory, sheet_hwnd) {
        sync_tab(ctx, sheet_hwnd);
        return false;
    }
    activate(ctx, memory, sheet_hwnd, index, index >= current || current == usize::MAX);
    sync_tab(ctx, sheet_hwnd);
    true
}

/// The tab control's selection on the page shown.
fn sync_tab(ctx: &ApiContext, sheet_hwnd: u32) {
    let (tabs, current) = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&sheet_hwnd).map(|s| (s.tabs, s.current)).unwrap_or((0, usize::MAX));
    if tabs != 0 && current != usize::MAX {
        crate::win32::tabs::select_tab(ctx, tabs, current);
    }
}

/// PSM_ADDPAGE: a page (an HPROPSHEETPAGE) added at the end, with its tab.
fn add_page(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, handle: u32) -> bool {
    let Some(wide) = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&sheet_hwnd).map(|s| s.wide) else {
        return false;
    };
    let page_wide = wide || ctx.shared.borrow().gui.unicode_pages.contains(&handle);
    let Some(page) = load_page(ctx, memory, handle, page_wide) else {
        return false;
    };
    let title = page.title.clone();
    let Some((tabs, index)) = with_sheet(ctx, sheet_hwnd, |s| {
        s.pages.push(page);
        (s.tabs, s.pages.len() - 1)
    }) else {
        return false;
    };
    if tabs != 0 {
        crate::win32::tabs::insert_tab(ctx, tabs, index, title);
        set_tab_icons(ctx, sheet_hwnd);
    }
    true
}

/// PSM_REMOVEPAGE: a page (by its handle, else its index) taken out with
/// its tab and its window; the current one is first replaced by the next
/// page (or the one before the last).
fn remove_page(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, index: usize, handle: u32) -> bool {
    let Some(sheet) = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&sheet_hwnd).cloned() else {
        return false;
    };
    let index = if handle != 0 { sheet.pages.iter().position(|p| p.handle == handle) } else { Some(index) };
    let Some(index) = index.filter(|&i| i < sheet.pages.len()) else {
        return false;
    };
    if index == sheet.current && sheet.pages.len() > 1 {
        let next = if index + 1 < sheet.pages.len() { index + 1 } else { index - 1 };
        activate(ctx, memory, sheet_hwnd, next, next > index);
    }
    let removed = with_sheet(ctx, sheet_hwnd, |s| {
        let page = s.pages.remove(index);
        if s.current == index {
            s.current = usize::MAX;
        } else if s.current != usize::MAX && s.current > index {
            s.current -= 1;
        }
        s.changed.retain(|&h| h != page.hwnd);
        page
    });
    if let Some(page) = removed {
        if page.hwnd != 0 {
            user::destroy_window(ctx, memory, page.hwnd);
        }
        ctx.shared.borrow_mut().heap.free(page.psp);
    }
    if sheet.tabs != 0 {
        crate::win32::tabs::delete_tab(ctx, sheet.tabs, index);
        set_tab_icons(ctx, sheet_hwnd);
    }
    sync_tab(ctx, sheet_hwnd);
    true
}

/// The sheet frame's dialog procedure.
pub fn sheet_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let answer = |value: u32| {
        controls::set_msg_result(ctx, hwnd, value);
        1
    };
    let wide = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&hwnd).map(|s| s.wide).unwrap_or(false);
    let wizard = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&hwnd).map(|s| s.wizard).unwrap_or(true);
    match msg {
        WM_INITDIALOG => 0,
        WM_COMMAND if wparam >> 16 == 0 => {
            match wparam & 0xFFFF {
                ID_BACK => press(ctx, memory, hwnd, 0),
                ID_NEXT => press(ctx, memory, hwnd, 1),
                ID_FINISH => press(ctx, memory, hwnd, 2),
                // Enter presses the default button: Next (or Finish) in a wizard.
                IDOK if wizard => {
                    let finish = controls::dialog_item_of(ctx, hwnd, ID_FINISH);
                    let finish_shown = ctx.shared.borrow().gui.window(finish).is_some_and(|w| w.visible && !w.disabled);
                    press(ctx, memory, hwnd, if finish_shown { 2 } else { 1 });
                }
                IDOK => press(ctx, memory, hwnd, 3),
                ID_APPLY => press(ctx, memory, hwnd, 4),
                IDCANCEL => press(ctx, memory, hwnd, 5),
                _ => return 0,
            }
            1
        }
        // PSM_SETCURSEL (index, or the page's handle): PSN_KILLACTIVE to
        // the current page, PSN_SETACTIVE to the new one.
        0x465 => {
            let index = if lparam != 0 {
                ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&hwnd).and_then(|s| s.pages.iter().position(|p| p.handle == lparam))
            } else {
                Some(wparam as usize)
            };
            let selected = index.is_some_and(|index| select_page(ctx, memory, hwnd, index));
            answer(u32::from(selected))
        }
        // PSM_ADDPAGE (HPROPSHEETPAGE), PSM_REMOVEPAGE (index, handle).
        0x467 => answer(u32::from(add_page(ctx, memory, hwnd, lparam))),
        0x466 => answer(u32::from(remove_page(ctx, memory, hwnd, wparam as usize, lparam))),
        // PSM_CHANGED (the page): Apply enabled; PSM_UNCHANGED: disabled
        // again once no page is changed.
        0x468 => {
            with_sheet(ctx, hwnd, |s| {
                if !s.changed.contains(&wparam) {
                    s.changed.push(wparam);
                }
            });
            set_apply(ctx, memory, hwnd, true);
            answer(0)
        }
        0x46D => {
            let any = with_sheet(ctx, hwnd, |s| {
                s.changed.retain(|&h| h != wparam);
                !s.changed.is_empty()
            });
            set_apply(ctx, memory, hwnd, any.unwrap_or(false));
            answer(0)
        }
        // From the tab control (#732): a tab clicked. TCN_SELCHANGING
        // asks the current page (PSN_KILLACTIVE: TRUE keeps it, and the
        // tab); TCN_SELCHANGE shows the tab's page.
        WM_NOTIFY if wparam == ID_TABS => {
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, lparam);
            match view.get32(memory, 2) {
                TCN_SELCHANGING => {
                    let refuse = !can_leave(ctx, memory, hwnd);
                    answer(u32::from(refuse))
                }
                TCN_SELCHANGE => {
                    let tabs = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&hwnd).map(|s| s.tabs).unwrap_or(0);
                    let index = crate::win32::tabs::current_tab(ctx, tabs);
                    if index >= 0 {
                        activate(ctx, memory, hwnd, index as usize, true);
                    }
                    sync_tab(ctx, hwnd);
                    answer(0)
                }
                _ => 0,
            }
        }
        // PSM_SETCURSELID
        0x472 => {
            let index = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&hwnd).and_then(|s| s.pages.iter().position(|p| p.resource_id == lparam));
            if let Some(index) = index {
                activate(ctx, memory, hwnd, index, true);
            }
            answer(u32::from(index.is_some()))
        }
        // PSM_SETWIZBUTTONS: PSWIZB_BACK 1, NEXT 2, FINISH 4, DISABLEDFINISH 8
        0x470 => {
            let finish = lparam & 0xC != 0;
            set_button(ctx, memory, hwnd, ID_BACK, true, lparam & 1 != 0);
            set_button(ctx, memory, hwnd, ID_NEXT, !finish, lparam & 2 != 0);
            set_button(ctx, memory, hwnd, ID_FINISH, finish, lparam & 4 != 0);
            answer(0)
        }
        // PSM_PRESSBUTTON
        0x471 => {
            press(ctx, memory, hwnd, wparam);
            answer(0)
        }
        // PSM_SETFINISHTEXTA/W: Finish replaces Back and Next.
        0x473 | 0x479 => {
            let label = text(memory, lparam, msg == 0x479);
            let item = controls::dialog_item_of(ctx, hwnd, ID_FINISH);
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(item) {
                window.title = String::from_utf16_lossy(&label);
            }
            set_button(ctx, memory, hwnd, ID_BACK, false, false);
            set_button(ctx, memory, hwnd, ID_NEXT, false, false);
            set_button(ctx, memory, hwnd, ID_FINISH, true, true);
            answer(0)
        }
        // PSM_SETTITLEA/W (style, text or a string resource's id):
        // PSH_PROPTITLE puts "Properties for " before it.
        0x46F | 0x478 => {
            let mut title = if lparam < 0x10000 {
                let instance = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&hwnd).map(|s| s.instance).unwrap_or(0);
                let module = if instance != 0 { instance } else { ctx.image_base };
                user::resource_string_units(memory, module, lparam).unwrap_or_default()
            } else {
                text(memory, lparam, msg == 0x478)
            };
            if wparam & PSH_PROPTITLE != 0 {
                title = [units("Properties for "), title].concat();
            }
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.title = String::from_utf16_lossy(&title);
                window.nc_dirty = true;
            }
            answer(0)
        }
        // PSM_GETCURRENTPAGEHWND
        0x476 => answer(current_page(ctx, hwnd).1),
        // PSM_ISDIALOGMESSAGE
        0x475 => {
            let result = controls::is_dialog_message_for(ctx, memory, hwnd, lparam);
            answer(result)
        }
        // PSM_QUERYSIBLINGS: forwarded to the pages until one answers.
        0x46C => {
            let pages: Vec<u32> = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&hwnd).map(|s| s.pages.iter().map(|p| p.hwnd).filter(|&h| h != 0).collect()).unwrap_or_default();
            for page in pages {
                let result = user::send(ctx, memory, page, 0x46C, wparam, lparam);
                if result != 0 {
                    return answer(result);
                }
            }
            answer(0)
        }
        // PSM_CANCELTOCLOSE
        0x46B => {
            let item = controls::dialog_item_of(ctx, hwnd, IDCANCEL);
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(item) {
                window.title = "Close".into();
            }
            answer(0)
        }
        // PSM_INDEXTOHWND, PSM_HWNDTOINDEX, PSM_INDEXTOPAGE, PSM_PAGETOINDEX, PSM_INDEXTOID, PSM_IDTOINDEX
        0x481..=0x485 => {
            let shared = ctx.shared.borrow();
            let pages = shared.gui.ext.get::<Controls>().property_sheets.get(&hwnd).map(|s| s.pages.clone()).unwrap_or_default();
            drop(shared);
            let value = match msg {
                0x481 => pages.get(wparam as usize).map(|p| p.hwnd).unwrap_or(0),
                0x482 => pages.iter().position(|p| p.hwnd == wparam).map(|i| i as u32).unwrap_or(u32::MAX),
                0x483 => pages.get(wparam as usize).map(|p| p.handle).unwrap_or(0),
                0x484 => pages.iter().position(|p| p.handle == lparam).map(|i| i as u32).unwrap_or(u32::MAX),
                _ => pages.get(wparam as usize).map(|p| p.resource_id).unwrap_or(0),
            };
            answer(value)
        }
        // PSM_GETTABCONTROL
        0x474 => answer(controls::dialog_item_of(ctx, hwnd, ID_TABS)),
        // PSM_SETHEADERTITLE, PSM_SETHEADERSUBTITLE, PSM_RECALCPAGESIZES
        0x47D..=0x480 | 0x488 => answer(0),
        WM_DESTROY => {
            let _ = wide;
            0
        }
        _ => 0,
    }
}

/// SysTabControl32 (`tabs`). A property sheet's holds a tab a page
/// (#732; none in a wizard, where it is hidden), which the sheet keeps on
/// its current page; MFC reads it (TCM_GETITEMCOUNT, TCM_GETCURSEL).
pub fn tab_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    crate::win32::tabs::tab_proc(ctx, memory, hwnd, msg, wparam, lparam)
}

// ── List view (SysListView32) ───────────────────────────────────────────

const ROW_HEIGHT: i32 = 16;
const HEADER_HEIGHT: i32 = 18;
/// The views (LVS_TYPEMASK of the style, or LVM_SETVIEW's LV_VIEW_*).
const LVS_ICON: u32 = 0;
const LVS_REPORT: u32 = 1;
const LVS_SMALLICON: u32 = 2;
const LVS_LIST: u32 = 3;
const LVIF_IMAGE: u32 = 0x2;
/// What a large icon's cell is wider and higher than its image list's
/// images (SM_CXICONSPACING and SM_CYICONSPACING, 75, less SM_CXICON;
/// Windows, lvicon927.c: a spacing of 43 x 43 with no image list, 59 with
/// images of 16, 75 with 32, 91 with 48).
const ICON_SPACING: i32 = 43;
/// The narrowest column of a list view, less its image (Windows: 96
/// with no image list, 112 with images of 16).
const LIST_COLUMN: i32 = 96;
const LVS_AUTOARRANGE: u32 = 0x100;
const LVS_ALIGNLEFT: u32 = 0x800;
const LVS_EX_CHECKBOXES: u32 = 0x4;
/// LVCOLUMN's fmt: where a column's texts go (#606).
const LVCFMT_RIGHT: u32 = 0x1;
const LVCFMT_CENTER: u32 = 0x2;
const LVCFMT_JUSTIFYMASK: u32 = 0x3;
/// LVCOLUMN's mask: iOrder, the column's place left to right (#605).
const LVCF_ORDER: u32 = 0x20;
const LVS_NOCOLUMNHEADER: u32 = 0x4000;
const LVIS_FOCUSED: u32 = 0x1;
const LVIS_SELECTED: u32 = 0x2;
const LVIS_STATEIMAGEMASK: u32 = 0xF000;
const LVN_ITEMCHANGED: u32 = -101i32 as u32;
/// An item dragged with the left or the right button (#741).
const LVN_BEGINDRAG: u32 = -109i32 as u32;
const LVN_BEGINRDRAG: u32 = -111i32 as u32;
/// A virtual list's rows from one to another changed state
/// (NMLVODSTATECHANGE, #765).
const LVN_ODSTATECHANGED: u32 = -115i32 as u32;
/// A drag on no item: a marquee may start (a plain NMHDR; non-zero
/// refuses it, #764).
const LVN_MARQUEEBEGIN: u32 = -156i32 as u32;
const LVS_SINGLESEL: u32 = 0x4;
const MK_SHIFT: u32 = 0x4;
const MK_CONTROL: u32 = 0x8;
const NM_CLICK: u32 = -2i32 as u32;
const NM_DBLCLK: u32 = -3i32 as u32;
const NM_RETURN: u32 = -4i32 as u32;
/// An item opened: double-clicked, or Enter pressed on it.
const LVN_ITEMACTIVATE: u32 = -114i32 as u32;
/// A key went down in the list (NMLVKEYDOWN: the virtual key).
const LVN_KEYDOWN: u32 = -155i32 as u32;
const LVN_GETDISPINFOA: u32 = -150i32 as u32;
const LVN_GETDISPINFOW: u32 = -177i32 as u32;
/// The list asks its parent for every item (LVM_SETITEMCOUNT says how many).
const LVS_OWNERDATA: u32 = 0x1000;
/// `pszText` of an item whose text the parent gives when asked.
const LPSTR_TEXTCALLBACK: u32 = u32::MAX;

#[derive(Clone, Debug, Default)]
struct ListItem {
    /// Text of the item and its subitems, as UTF-16 (a W program's
    /// whole, #717).
    texts: Vec<Vec<u16>>,
    /// Which of them the parent gives when asked (LVN_GETDISPINFO): bit
    /// `n` for subitem `n`. Subitems never given a text are asked for too,
    /// as Windows does.
    callback: u64,
    /// Which subitems were given a text of their own.
    given: u64,
    state: u32,
    lparam: u32,
    /// Its image in the list's image lists (LVIF_IMAGE).
    image: i32,
    /// Where it is in large or small icons (#977): Windows' point of the
    /// item, the top left of a large icon's image (of a small icon's
    /// cell), in the items' coordinates; None until it takes a place
    /// (`place_icons`), and again in the other of the two views.
    place: Option<(i32, i32)>,
}

impl ListItem {
    /// Set subitem `sub`'s text, or make the parent give it (None).
    fn set_text(&mut self, sub: usize, value: Option<Vec<u16>>) {
        if self.texts.len() <= sub {
            self.texts.resize(sub + 1, Vec::new());
        }
        let bit = 1u64 << sub.min(63);
        match value {
            Some(value) => {
                self.texts[sub] = value;
                self.callback &= !bit;
                self.given |= bit;
            }
            None => {
                self.texts[sub].clear();
                self.callback |= bit;
                self.given &= !bit;
            }
        }
    }

    fn is_callback(&self, sub: usize) -> bool {
        let bit = 1u64 << sub.min(63);
        self.callback & bit != 0 || (sub > 0 && self.given & bit == 0)
    }
}

/// A list view's rows. A list that keeps its items has one ListItem a
/// row. A virtual one (LVS_OWNERDATA) keeps, as Windows does, only how
/// many rows its owner has, which are selected (in ranges, #765) and the
/// other states (focus, ...) of the rows that have one: the owner gives
/// the rest when asked (LVN_GETDISPINFO), so 100 million rows cost
/// nothing, all of them selected included (#356).
#[derive(Clone, Debug, Default)]
struct Rows {
    kept: Vec<ListItem>,
    /// LVS_OWNERDATA: the owner's rows.
    virtual_rows: Option<VirtualRows>,
    /// Bumped whenever rows come, go or move: a sort that called the
    /// program finds out whether the rows it sorted are still those
    /// (#712).
    generation: u64,
}

/// A virtual list's rows: their count, the selected ones and the states
/// but LVIS_SELECTED not 0.
#[derive(Clone, Debug, Default)]
struct VirtualRows {
    count: usize,
    states: std::collections::BTreeMap<usize, u32>,
    selected: crate::win32::listselect::Ranges,
}

impl VirtualRows {
    fn state(&self, index: usize) -> u32 {
        self.states.get(&index).copied().unwrap_or(0) | if self.selected.contains(index) { LVIS_SELECTED } else { 0 }
    }
}

impl Rows {
    /// A virtual list's row: everything asked of the owner.
    fn owner_row(state: u32) -> ListItem {
        ListItem { callback: u64::MAX, state, ..ListItem::default() }
    }

    fn is_virtual(&self) -> bool {
        self.virtual_rows.is_some()
    }

    fn len(&self) -> usize {
        match &self.virtual_rows {
            Some(rows) => rows.count,
            None => self.kept.len(),
        }
    }

    fn get(&self, index: usize) -> Option<ListItem> {
        match &self.virtual_rows {
            Some(rows) => (index < rows.count).then(|| Rows::owner_row(rows.state(index))),
            None => self.kept.get(index).cloned(),
        }
    }

    fn state(&self, index: usize) -> Option<u32> {
        match &self.virtual_rows {
            Some(rows) => (index < rows.count).then(|| rows.state(index)),
            None => self.kept.get(index).map(|item| item.state),
        }
    }

    /// Set row `index`'s state; its old one, or None past the rows.
    fn set_state(&mut self, index: usize, state: u32) -> Option<u32> {
        match &mut self.virtual_rows {
            Some(rows) => {
                if index >= rows.count {
                    return None;
                }
                let old = rows.state(index);
                let rest = state & !LVIS_SELECTED;
                if rest == 0 {
                    rows.states.remove(&index);
                } else {
                    rows.states.insert(index, rest);
                }
                if state & LVIS_SELECTED != 0 {
                    rows.selected.add(index, index + 1);
                } else {
                    rows.selected.remove(index, index + 1);
                }
                Some(old)
            }
            None => self.kept.get_mut(index).map(|item| core::mem::replace(&mut item.state, state)),
        }
    }

    /// The rows whose state may have bits other than LVIS_SELECTED, with
    /// it: every row of a list that keeps its items, only those with one
    /// of a virtual list (whose selection is in ranges: `selected_count`,
    /// `next`).
    fn states(&self) -> Vec<(usize, u32)> {
        match &self.virtual_rows {
            Some(rows) => rows.states.keys().map(|&i| (i, rows.state(i))).collect(),
            None => self.kept.iter().map(|item| item.state).enumerate().collect(),
        }
    }

    /// How many rows are selected (LVM_GETSELECTEDCOUNT).
    fn selected_count(&self) -> usize {
        match &self.virtual_rows {
            Some(rows) => rows.selected.count(),
            None => self.kept.iter().filter(|item| item.state & LVIS_SELECTED != 0).count(),
        }
    }

    /// The selected rows, at most `limit` of them, in order.
    fn selected(&self, limit: usize) -> Vec<usize> {
        match &self.virtual_rows {
            Some(rows) => rows.selected.iter().flat_map(|(s, e)| s..e).take(limit).collect(),
            None => self.kept.iter().enumerate().filter(|(_, item)| item.state & LVIS_SELECTED != 0).map(|(i, _)| i).take(limit).collect(),
        }
    }

    /// A virtual list's selected rows, to change in ranges (#765).
    fn selection_mut(&mut self) -> Option<(&mut crate::win32::listselect::Ranges, usize)> {
        self.virtual_rows.as_mut().map(|rows| (&mut rows.selected, rows.count))
    }

    /// The first row from `start` on with any of the `wanted` state bits
    /// (all rows when 0).
    fn next(&self, start: usize, wanted: u32) -> Option<usize> {
        if wanted == 0 {
            return (start < self.len()).then_some(start);
        }
        match &self.virtual_rows {
            Some(rows) => {
                let selected = if wanted & LVIS_SELECTED != 0 { rows.selected.next_from(start).filter(|&i| i < rows.count) } else { None };
                let other = rows.states.range(start..).find(|(_, s)| **s & wanted != 0).map(|(&i, _)| i);
                match (selected, other) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                }
            }
            None => self.kept.iter().enumerate().skip(start).find(|(_, item)| item.state & wanted != 0).map(|(i, _)| i),
        }
    }

    /// Insert a row at `at` (at the end if past it); where it went. A
    /// virtual list's new row is its last, as on Windows.
    fn insert(&mut self, at: usize, item: ListItem) -> usize {
        self.generation += 1;
        match &mut self.virtual_rows {
            Some(rows) => {
                rows.count += 1;
                rows.count - 1
            }
            None => {
                let at = at.min(self.kept.len());
                self.kept.insert(at, item);
                at
            }
        }
    }

    /// Remove row `index`; the rows after it move up one.
    fn remove(&mut self, index: usize) -> bool {
        self.generation += 1;
        match &mut self.virtual_rows {
            Some(rows) => {
                if index >= rows.count {
                    return false;
                }
                rows.count -= 1;
                let after = rows.states.split_off(&index);
                rows.states.extend(after.into_iter().filter(|(i, _)| *i != index).map(|(i, s)| (i - 1, s)));
                rows.selected.delete_row(index);
                true
            }
            None => index < self.kept.len() && {
                self.kept.remove(index);
                true
            },
        }
    }

    fn clear(&mut self) {
        self.generation += 1;
        self.kept.clear();
        if let Some(rows) = &mut self.virtual_rows {
            *rows = VirtualRows::default();
        }
    }

    /// LVM_SETITEMCOUNT on a virtual list: `count` rows, the states of
    /// those past them gone.
    fn set_virtual_count(&mut self, count: usize) {
        self.generation += 1;
        let rows = self.virtual_rows.get_or_insert_with(Default::default);
        rows.count = count;
        let _ = rows.states.split_off(&count);
        rows.selected.truncate(count);
        self.kept = Vec::new();
    }

    /// Row `index` of a list that keeps its items, to change.
    fn kept_mut(&mut self, index: usize) -> Option<&mut ListItem> {
        if self.is_virtual() { None } else { self.kept.get_mut(index) }
    }

    /// The labels of a list that keeps its items (None: the parent's).
    fn labels(&self) -> impl Iterator<Item = Option<&[u16]>> {
        self.kept.iter().map(|item| (!item.is_callback(0)).then(|| item.texts.first().map_or(&[][..], |t| &t[..])))
    }

    /// Put the kept rows in `order` (row `i` becomes row `order[i]`'s),
    /// which names each row once (#712).
    fn reorder(&mut self, order: &[usize]) {
        debug_assert_eq!(order.len(), self.kept.len());
        let mut old: Vec<Option<ListItem>> = core::mem::take(&mut self.kept).into_iter().map(Some).collect();
        self.kept = order.iter().filter_map(|&i| old.get_mut(i).and_then(Option::take)).collect();
        // Anything not named stays, after (never so: `order` is whole).
        self.kept.extend(old.into_iter().flatten());
        self.generation += 1;
    }
}

/// A list view: columns, rows, checkboxes and one selection, in report
/// view or as icons (large, small, a list), with its image lists.
#[derive(Clone, Debug, Default)]
pub struct ListView {
    /// The columns' titles (UTF-16) and widths.
    columns: Vec<(Vec<u16>, i32)>,
    items: Rows,
    ex_style: u32,
    top: usize,
    /// A report view scrolled sideways: the pixels left of its client
    /// area (its horizontal scroll bar's position, #881).
    left: i32,
    /// Image lists: LVSIL_NORMAL, LVSIL_SMALL, LVSIL_STATE.
    images: [u32; 3],
    /// LVM_SETVIEW's view (LV_VIEW_*), over the style's.
    view: Option<u32>,
    /// Its column header (SysHeader32, #534), once made.
    header: u32,
    /// The label being edited (#532).
    edit: Option<LabelEdit>,
    /// An item clicked again on its label (LVS_EDITLABELS), edited when
    /// no double click follows: pressed (false), then let go there and
    /// waiting for the double-click time (true).
    slow_click: Option<(usize, bool)>,
    /// LVM_SETBKCOLOR's, LVM_SETTEXTCOLOR's and LVM_SETTEXTBKCOLOR's
    /// colours (COLORREFs; CLR_NONE, CLR_DEFAULT), else the system's.
    bk_colour: Option<u32>,
    text_colour: Option<u32>,
    text_bk_colour: Option<u32>,
    /// An LVM_SORTITEMS(EX) calling the program (#712): another one
    /// meanwhile fails.
    sorting: bool,
    /// The selection mark (LVM_GETSELECTIONMARK): where a Shift click's
    /// range starts (#743).
    mark: Option<usize>,
    /// The marquee being dragged on no item (#764): its frame on the
    /// client, drawn dotted over the items.
    marquee: Option<crate::win32::gfx::Rect>,
    /// An icon view scrolled (#898): in list view the columns left of its
    /// client area, in large and small icons the pixels above it.
    scrolled: i32,
    /// Large and small icons scrolled across (#927): the pixels left of
    /// the client area.
    scrolled_across: i32,
    /// A list view's column width as LVM_SETCOLUMNWIDTH set it (#918).
    list_column: Option<i32>,
    /// LVM_SETICONSPACING's spacing of large icons, each way (#918).
    icon_spacing: (Option<i32>, Option<i32>),
    /// The client area the items added since the list was last asked
    /// where its items are take their places in (#977): Windows places
    /// them when it is next asked (`settle_icons`), with the room as it
    /// was before the bars they bring.
    room: Option<(i32, i32)>,
    /// The view its items were last laid out in: large and small icons
    /// take new places when it changes from one to the other (#977).
    shown_view: Option<u32>,
    /// A list view's column as measured when the view changed from large
    /// icons (#976): the small images, the widest label and 12.
    measured_column: Option<i32>,
    /// Whether large and small icons' bars (across, down) have been
    /// shown (#978: a bar that never was keeps a window's first range).
    bars_shown: [bool; 2],
    /// The range a large or small icons' bar (across, down) was last
    /// given while not shown (#989: a view that fits its client area but
    /// reaches left of or above it, Windows' 0..146 page 147).
    bars_set: [Option<(i32, u32)>; 2],
    /// Large and small icons' view rectangle (#989): their items' bounds
    /// and the origin (left, top, right, bottom, in the items'
    /// coordinates), what it was taken from (the items' extent, the
    /// window's room and the view) and each bar's way then (`IconBar`).
    /// Taken again only when those change, not when the view scrolls.
    view_rect: Option<((i32, i32, i32, i32), (Option<(i32, i32, i32, i32)>, (i32, i32), u32), [IconBar; 2])>,
    /// LVA_SNAPTOGRID moved the items since the bars last followed
    /// them: the view rectangle stays as it was (#989).
    snapped: bool,
    /// The cell large and small icons added look for a free one from
    /// (#977): the one after the last found, from the first again once
    /// an item is moved or deleted or the icons are arranged.
    free_slot: i64,
    /// Where the list was when its scroll bars last followed it: down
    /// (the top row, or the icons' pixels) and across (the report's
    /// pixels, or the list view's columns). The bars move by what the
    /// list moved since, not to where it is (`sync_list_scroll`).
    synced: (i32, i32),
    /// What its bars were asked to move by since then (down, across):
    /// `move_list`.
    asked: (i32, i32),
    /// An item an icon view brings into view when its bars next follow
    /// it (LVM_ENSUREVISIBLE, the keys: its place needs the labels).
    reveal: Option<usize>,
    /// The widths of an icon view's labels, in font `.0`: their cells'
    /// width and how far the items reach. Kept while no label, image
    /// list or font changes (`listview_proc`), so that a list filled
    /// item by item measures each label once.
    widths: Option<(u32, Vec<i32>)>,
    /// Large icons' labels as measured in font `.0` (#975), kept as the
    /// widths are, and not measured again when the spacing changes
    /// (Windows' labels stay as they were after LVM_SETICONSPACING).
    boxes: Option<(u32, Vec<LabelBox>)>,
    /// Version 6's small icons' rows as last measured (#1087;
    /// `measure_small_rows`): whether the list had the Explorer theme
    /// then, and the small images' height (0 for none; a list taken away
    /// leaves it).
    small_rows: (bool, i32),
}

/// A large or small icons' scroll bar's way (#989; `ListView::view_rect`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum IconBar {
    /// Not shown: its range as it was (`sync_list_scroll`).
    #[default]
    Hidden,
    /// Not shown, but given the view's range, which its page holds.
    Set,
    /// Shown.
    Shown,
}

/// A large icon's label as Windows measures it (#975): its box's width
/// (the text and 4), and its lines when its item is not the focused one
/// (`folded`, 2 at most) and when it is (`lines`); 0 and 0 for a label
/// that stays on one line, LVS_NOLABELWRAP's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LabelBox {
    width: i32,
    folded: i32,
    lines: i32,
}

/// A label edited in place (LVM_EDITLABEL): its Edit control and item;
/// `ending` once LVN_ENDLABELEDIT is on its way (the edit losing the focus
/// meanwhile ends nothing more).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LabelEdit {
    hwnd: u32,
    item: usize,
    ending: bool,
}

impl ListView {
    /// Whether `sub` is an item's (0) or a column's subitem.
    fn is_subitem(&self, sub: usize) -> bool {
        sub == 0 || sub < self.columns.len()
    }

    /// Rows moved: the label being edited and the item clicked again
    /// follow their items (`new` gives a row's new index).
    fn remap(&mut self, new: impl Fn(usize) -> usize) {
        if let Some(edit) = &mut self.edit {
            edit.item = new(edit.item);
        }
        if let Some((item, _)) = &mut self.slow_click {
            *item = new(*item);
        }
        self.mark = self.mark.map(&new);
    }
}

const LVS_NOSCROLL: u32 = 0x2000;
const LVS_NOLABELWRAP: u32 = 0x80;
/// LVM_ARRANGE's LVA_SNAPTOGRID.
const LVA_SNAPTOGRID: u32 = 5;
const LVS_SORTASCENDING: u32 = 0x10;
const LVS_SORTDESCENDING: u32 = 0x20;
const LVS_OWNERDRAWFIXED: u32 = 0x400;

fn list_style(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.style)
}

/// Whether a list keeps its items in its labels' order
/// (LVS_SORTASCENDING, LVS_SORTDESCENDING; neither a virtual nor an
/// LVS_OWNERDRAWFIXED one, as Wine's LISTVIEW_InsertItemT), and which way:
/// Some(descending) (#712).
fn label_order(ctx: &ApiContext, hwnd: u32) -> Option<bool> {
    let style = list_style(ctx, hwnd);
    (style & (LVS_SORTASCENDING | LVS_SORTDESCENDING) != 0 && style & (LVS_OWNERDATA | LVS_OWNERDRAWFIXED) == 0).then_some(style & LVS_SORTDESCENDING != 0)
}

/// Whether a list refuses a label the parent gives (LPSTR_TEXTCALLBACK):
/// a sorted one does, its insert and its set failing (#712).
fn refuses_callback_label(ctx: &ApiContext, hwnd: u32) -> bool {
    list_style(ctx, hwnd) & (LVS_SORTASCENDING | LVS_SORTDESCENDING) != 0
}

/// Whether LVM_INSERTITEM takes an LVITEM at `item` (its iItem `index`,
/// its iSubItem `sub`), as Wine's LISTVIEW_InsertItemT and its tests
/// (#725): a virtual list takes any (the item goes last); no LVITEM and a
/// subitem fail (-1, Windows' too in Wine's test_create); a negative
/// index fails unless the list puts the item where its label sorts
/// (`sorted`); an index past the end is the end.
fn insert_index_valid(virtual_list: bool, sorted: bool, item: u32, index: i32, sub: u32) -> bool {
    virtual_list || (item != 0 && sub == 0 && (index >= 0 || sorted))
}

/// Where row `i` is once row `from` moved to `to`.
fn moved(i: usize, from: usize, to: usize) -> usize {
    if i == from {
        to
    } else if from < to && i > from && i <= to {
        i - 1
    } else if to < from && i >= to && i < from {
        i + 1
    } else {
        i
    }
}

/// A sorted list's item `index`, its label changed, goes where an item
/// inserted with that label would, among the others (#712).
fn resort_label(ctx: &ApiContext, hwnd: u32, index: usize) {
    let Some(descending) = label_order(ctx, hwnd) else { return };
    with_list(ctx, hwnd, |list| {
        if list.items.is_virtual() || index >= list.items.kept.len() {
            return;
        }
        let item = list.items.kept.remove(index);
        let label = item.texts.first().cloned().unwrap_or_default();
        let to = crate::win32::listsort::sorted_place(list.items.labels(), &label, descending);
        list.items.kept.insert(to, item);
        if to != index {
            list.items.generation += 1;
            list.remap(|i| moved(i, index, to));
        }
    });
}

/// LVM_SORTITEMS(lParamSort, PFNLVCOMPARE) and LVM_SORTITEMSEX (#712):
/// the program's `compare(a, b, lParamSort)` orders the items, given their
/// lParams, or (`by_index`) their indexes as they were before the sort
/// (Wine sorts a copy and the program may read the items by them, which
/// stay where they were until the end). The items take their states
/// (selection, focus) along. Fails for a virtual list, without a
/// function, during another sort, when a call fails, and when the
/// function changed the rows meanwhile; 1 or no item is sorted.
fn sort_items(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, compare: u32, lparam_sort: u32, by_index: bool) -> u32 {
    if compare == 0 {
        return 0;
    }
    let Some((params, generation)) = with_list(ctx, hwnd, |list| {
        (!list.items.is_virtual() && !list.sorting).then(|| (list.items.kept.iter().map(|item| item.lparam).collect::<Vec<u32>>(), list.items.generation))
    }) else {
        return 0;
    };
    if params.len() < 2 {
        return 1;
    }
    with_list(ctx, hwnd, |list| list.sorting = true);
    let x64 = memory.ptr_size() == 8;
    let mut order: Vec<usize> = (0..params.len()).collect();
    let sorted = crate::win32::listsort::merge_sort(&mut order, |a, b| {
        let (a, b) = if by_index { (a as u32, b as u32) } else { (params[a], params[b]) };
        let answer = if x64 {
            memory.call_guest_at(u64::from(compare), &[u64::from(a), u64::from(b), u64::from(lparam_sort)]).map(|r| r as u32)
        } else {
            memory.call_guest(compare, &[a, b, lparam_sort])
        };
        answer.map(|r| r as i32).ok_or(())
    });
    // The program may have destroyed the list meanwhile.
    if !is_window(ctx, hwnd) {
        return 0;
    }
    let done = with_list(ctx, hwnd, |list| {
        list.sorting = false;
        if sorted.is_err() || list.items.generation != generation || list.items.kept.len() != order.len() {
            return false;
        }
        // (Large and small icons' places stay where they were, the items
        // sorted into them in order, as before #977 they were laid out
        // by their index; not measured.)
        let places: Vec<Option<(i32, i32)>> = list.items.kept.iter().map(|item| item.place).collect();
        list.items.reorder(&order);
        for (item, place) in list.items.kept.iter_mut().zip(places) {
            item.place = place;
        }
        let mut new = vec![0; order.len()];
        for (to, &from) in order.iter().enumerate() {
            new[from] = to;
        }
        list.remap(|i| new.get(i).copied().unwrap_or(i));
        true
    });
    invalidate_control(ctx, hwnd);
    u32::from(done)
}

fn with_list<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut ListView) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<Controls>().list_views.entry(hwnd).or_default())
}

/// Read an LVITEM's text (pszText at 20), in either character set.
fn item_text(memory: &mut dyn GuestMemory, item: u32, wide: bool) -> Option<Vec<u16>> {
    let va = lvi(memory, item, 5);
    (va >= 0x10000 && va != LPSTR_TEXTCALLBACK).then(|| text(memory, va, wide))
}

/// An LVITEM's text as the list keeps it: `None` for LPSTR_TEXTCALLBACK
/// (the parent gives it when asked), else the text (empty without one).
fn item_text_or_callback(memory: &mut dyn GuestMemory, item: u32, wide: bool) -> Option<Vec<u16>> {
    if lvi(memory, item, 5) == LPSTR_TEXTCALLBACK {
        None
    } else {
        Some(item_text(memory, item, wide).unwrap_or_default())
    }
}

/// Subitem `sub` of item `index`'s text: kept, or asked of the parent
/// (LVN_GETDISPINFO, in the parent's character set).
fn display_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, sub: usize) -> Vec<u16> {
    let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else {
        return Vec::new();
    };
    if !item.is_callback(sub) {
        return item.texts.get(sub).cloned().unwrap_or_default();
    }
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return Vec::new(),
    };
    let wide = crate::win32::controls::notifies_wide(ctx, parent);
    // NMLVDISPINFO: NMHDR, then an LVITEM; and a buffer for the text.
    const CAPACITY: u32 = 260;
    let x64 = memory.ptr_size() == 8;
    let header = crate::win32::x64::NMHDR.size(x64);
    let size = header + crate::win32::x64::LVITEM.size(x64);
    let block = ctx.shared.borrow_mut().heap.alloc(size + CAPACITY * 2).unwrap_or(0);
    if block == 0 {
        return Vec::new();
    }
    let _ = memory.write_bytes(block, &vec![0u8; (size + CAPACITY * 2) as usize]);
    let buffer = block + size;
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, if wide { LVN_GETDISPINFOW } else { LVN_GETDISPINFOA }].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let lvitem = block + header;
    for (field, value) in [(0, 1), (1, index as u32), (2, sub as u32), (5, buffer), (6, CAPACITY), (8, item.lparam)] {
        set_lvi(memory, lvitem, field, value);
    }
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    // The parent may point pszText at text of its own.
    let va = lvi(memory, lvitem, 5);
    let value = if va == LPSTR_TEXTCALLBACK { Vec::new() } else { text(memory, va, wide) };
    ctx.shared.borrow_mut().heap.free(block);
    value
}

/// LVITEM field `index` in the process's layout: mask, iItem, iSubItem,
/// state, stateMask, pszText, cchTextMax, iImage, lParam, ...
fn lvi(memory: &mut dyn GuestMemory, item: u32, index: usize) -> u32 {
    crate::win32::x64::View::new(memory, &crate::win32::x64::LVITEM, item).get32(memory, index)
}

/// LVCOLUMN field `index`: mask, fmt, cx, pszText, ...
fn lvc(memory: &mut dyn GuestMemory, column: u32, index: usize) -> u32 {
    crate::win32::x64::View::new(memory, &crate::win32::x64::LVCOLUMN, column).get32(memory, index)
}

fn set_lvi(memory: &mut dyn GuestMemory, item: u32, index: usize, value: u32) {
    crate::win32::x64::View::new(memory, &crate::win32::x64::LVITEM, item).set(memory, index, value);
}

/// Write `value` into a caller buffer of `capacity` characters: UTF-16
/// for a W caller, the code page's for an A one; the characters written.
fn put_text(memory: &mut dyn GuestMemory, va: u32, capacity: u32, value: &[u16], wide: bool) -> u32 {
    if va == 0 || capacity == 0 {
        return 0;
    }
    if wide {
        let count = value.len().min(capacity as usize - 1);
        unicode::write_wide(memory, va, &value[..count], true);
        count as u32
    } else {
        let mut bytes = unicode::wide_to_ansi(value);
        bytes.truncate(capacity as usize - 1);
        let count = bytes.len();
        bytes.push(0);
        let _ = memory.write_bytes(va, &bytes);
        count as u32
    }
}

/// Tell the parent about a list view event (WM_NOTIFY with NMLISTVIEW).
fn list_notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, new_state: u32, old_state: u32) {
    notify_list(ctx, memory, hwnd, code, item, 0, new_state, old_state);
}

/// NM_CLICK, NM_DBLCLK, NM_RCLICK (an NMITEMACTIVATE), LVN_BEGINDRAG
/// and LVN_BEGINRDRAG (an NMLISTVIEW) of item `item` (-1: none) at
/// client point `at` (ptAction); the parent's answer.
fn notify_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, at: (i32, i32)) -> u32 {
    // A click's iSubItem is the column under it (`click_subitem`).
    let sub = if matches!(code, NM_CLICK | NM_DBLCLK | crate::win32::header::NM_RCLICK) {
        let column = (view_of(ctx, hwnd) == LVS_REPORT).then(|| {
            let columns = with_list(ctx, hwnd, |list| list.columns.clone());
            report_layout(ctx, hwnd, &columns).column_at(at.0)
        });
        click_subitem(column)
    } else {
        0
    };
    notify_list_at(ctx, memory, hwnd, code, item, sub as u32, 0, 0, at)
}

/// NM_CLICK's iSubItem (NM_DBLCLK's and NM_RCLICK's too): in report
/// view (`column`: the column at the click's x, if any) the column
/// clicked, whether or not an item is under the click, and -1 past the
/// last column; 0 in the other views. Windows (#844: Server 2022 and
/// 2025, the MIRROR guest's run 50333635996), of a list with columns 60
/// and 80 wide: on an item's label 0, 0; on its row in the second
/// column -1, 1; below the rows there -1, 1 and in the first column
/// -1, 0; on its row past the columns -1, -1.
fn click_subitem(column: Option<Option<usize>>) -> i32 {
    match column {
        Some(Some(column)) => column as i32,
        Some(None) => -1,
        None => 0,
    }
}

/// What a press in the list is on.
enum Pressed {
    Item(usize),
    Nothing,
    /// The report view's scroll bar, which stepped or paged.
    Scrolled,
}

/// The item under client point (x, y) pressed; in report view the
/// scroll bar's arrows step and its track pages.
fn pressed_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32) -> Pressed {
    let view = view_of(ctx, hwnd);
    if view != LVS_REPORT {
        return icon_item_at(ctx, memory, hwnd, view, x, y).map_or(Pressed::Nothing, Pressed::Item);
    }
    let header = header_height(ctx, hwnd);
    let row_height = row_height(ctx, hwnd);
    let (top, total) = with_list(ctx, hwnd, |list| (list.top, list.items.len()));
    if y < header {
        return Pressed::Scrolled;
    }
    let index = top + ((y - header) / row_height) as usize;
    if index >= total {
        return Pressed::Nothing;
    }
    // Without LVS_EX_FULLROWSELECT (or LVS_OWNERDRAWFIXED) only the
    // item's checkbox, image and label's text are it: a press right of
    // the label or in another column is on no item (Wine's
    // LISTVIEW_HitTest with `select`, #776).
    if full_row(ctx, hwnd) || hit_test(ctx, memory, hwnd, x, y, false).0 == index as i32 { Pressed::Item(index) } else { Pressed::Nothing }
}

/// Whether a report view's whole row is its item, for pressing and hit
/// tests: LVS_EX_FULLROWSELECT or LVS_OWNERDRAWFIXED (Wine's
/// `is_fullrow`).
fn full_row(ctx: &ApiContext, hwnd: u32) -> bool {
    let owner_draw = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_OWNERDRAWFIXED != 0);
    owner_draw || with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_FULLROWSELECT != 0)
}

/// WM_NOTIFY with an NMLISTVIEW of item `item` (-1: none) and subitem
/// `sub` (LVN_COLUMNCLICK's column), in the process's layout; the
/// parent's answer.
#[allow(clippy::too_many_arguments)]
fn notify_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, sub: u32, new_state: u32, old_state: u32) -> u32 {
    notify_list_at(ctx, memory, hwnd, code, item, sub, new_state, old_state, (0, 0))
}

#[allow(clippy::too_many_arguments)]
fn notify_list_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, sub: u32, new_state: u32, old_state: u32, at: (i32, i32)) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) => (window.parent, window.id),
        None => return 0,
    };
    if parent == 0 {
        return 0;
    }
    let lparam = if item < 0 { 0 } else { with_list(ctx, hwnd, |list| list.items.get(item as usize).map(|i| i.lparam).unwrap_or(0)) };
    let x64 = memory.ptr_size() == 8;
    let size = crate::win32::x64::NMLISTVIEW.size(x64);
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::NMLISTVIEW, block);
    let changed = if code == LVN_ITEMCHANGED { 8 } else { 0 };
    for (index, value) in [(0, hwnd), (1, id), (2, code), (4, item as u32), (5, sub), (6, new_state), (7, old_state), (8, changed), (9, at.0 as u32), (10, at.1 as u32), (11, lparam)] {
        view.set(memory, index, value);
    }
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// Send LVN_KEYDOWN (NMLVKEYDOWN: NMHDR, WORD wVKey, UINT flags).
fn list_key_down(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, key: u32) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return,
    };
    let x64 = memory.ptr_size() == 8;
    let header = crate::win32::x64::NMHDR.size(x64);
    let block = ctx.shared.borrow_mut().heap.alloc(header + 8).unwrap_or(0);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (header + 8) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, LVN_KEYDOWN].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let _ = memory.write_bytes(block + header, &(key as u16).to_le_bytes());
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
}

/// Change rows' state bits, notifying the parent of each row that
/// changed, in order: (row, state, mask).
fn set_states(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, wanted: &[(usize, u32, u32)]) {
    let changes = with_list(ctx, hwnd, |list| {
        let mut changes = Vec::new();
        for &(index, state, mask) in wanted {
            if let Some(old) = list.items.state(index) {
                let new = (old & !mask) | (state & mask);
                if new != old {
                    list.items.set_state(index, new);
                    changes.push((index, new, old));
                }
            }
        }
        changes
    });
    for (index, new, old) in changes {
        list_notify(ctx, memory, hwnd, LVN_ITEMCHANGED, index as i32, new, old);
    }
    invalidate_control(ctx, hwnd);
}

/// The rows other than `keep` with any of the `bits`, those bits cleared
/// (a virtual list's selection is in ranges: `clear_selection`).
fn others_cleared(list: &ListView, keep: impl Fn(usize) -> bool, bits: u32) -> Vec<(usize, u32, u32)> {
    let bits = if list.items.is_virtual() { bits & !LVIS_SELECTED } else { bits };
    list.items.states().into_iter().filter(|&(i, s)| !keep(i) && s & bits != 0).map(|(i, _)| (i, 0, bits)).collect()
}

fn single_selection(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_SINGLESEL != 0)
}

/// The selection taken from the rows but `keep`. A virtual list's goes
/// whole, `keep` included, in one LVN_ITEMCHANGED of row -1 (none when
/// nothing was selected), as Windows' (Wine's test_ownerdata_multiselect,
/// #765); another list's row by row.
fn clear_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, keep: impl Fn(usize) -> bool) {
    let cleared = with_list(ctx, hwnd, |list| match list.items.selection_mut() {
        Some((selected, _)) => {
            let any = !selected.is_empty();
            selected.clear();
            Some(any)
        }
        None => None,
    });
    match cleared {
        Some(true) => {
            list_notify(ctx, memory, hwnd, LVN_ITEMCHANGED, -1, 0, LVIS_SELECTED);
            invalidate_control(ctx, hwnd);
        }
        Some(false) => {}
        None => {
            let wanted = with_list(ctx, hwnd, |list| others_cleared(list, keep, LVIS_SELECTED));
            set_states(ctx, memory, hwnd, &wanted);
        }
    }
}

/// Change an item's state bits (LVM_SETITEMSTATE's), notifying the
/// parent. Only that item changes, as on Windows (#744): selecting it
/// adds it to the selection, but for an LVS_SINGLESEL list's; focusing it
/// takes the focus from the item that had it (one item has the focus),
/// and the first item focused is the selection mark when there is none.
fn set_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, state: u32, mask: u32) {
    let single = single_selection(ctx, hwnd);
    let Some(virtual_list) = with_list(ctx, hwnd, |list| list.items.state(index).map(|_| list.items.is_virtual())) else { return };
    let set = state & mask;
    let clear = (if set & LVIS_SELECTED != 0 && single { LVIS_SELECTED } else { 0 }) | (set & LVIS_FOCUSED);
    // A virtual list's selection goes whole (#765).
    if clear & LVIS_SELECTED != 0 && virtual_list {
        clear_selection(ctx, memory, hwnd, |i| i == index);
    }
    let wanted = with_list(ctx, hwnd, |list| {
        if set & LVIS_FOCUSED != 0 && list.mark.is_none() && list.items.next(0, LVIS_FOCUSED).is_none() {
            list.mark = Some(index);
        }
        let mut wanted = if clear != 0 { others_cleared(list, |i| i == index, clear) } else { Vec::new() };
        wanted.push((index, state, mask));
        wanted
    });
    set_states(ctx, memory, hwnd, &wanted);
}

/// Item `index` selected and focused alone, the selection mark (a click,
/// an arrow key without Shift or Ctrl).
fn set_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    if with_list(ctx, hwnd, |list| list.items.state(index).is_none()) {
        return;
    }
    let virtual_list = with_list(ctx, hwnd, |list| list.items.is_virtual());
    if virtual_list {
        clear_selection(ctx, memory, hwnd, |i| i == index);
    }
    let wanted = with_list(ctx, hwnd, |list| {
        list.mark = Some(index);
        let mut wanted = others_cleared(list, |i| i == index, LVIS_SELECTED | LVIS_FOCUSED);
        wanted.push((index, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED));
        wanted
    });
    set_states(ctx, memory, hwnd, &wanted);
}

/// Every item deselected (a click on no item).
fn deselect_all(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    clear_selection(ctx, memory, hwnd, |_| false);
}

/// LVN_ODSTATECHANGED (NMLVODSTATECHANGE: NMHDR, iFrom, iTo, uNewState,
/// uOldState): a virtual list's rows `from` to `to` changed state (#765).
fn notify_od_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, (from, to): (usize, usize), new_state: u32, old_state: u32) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return,
    };
    let header = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    let block = ctx.shared.borrow_mut().heap.alloc(header + 16).unwrap_or(0);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (header + 16) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, LVN_ODSTATECHANGED].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    for (at, value) in [(0, from as u32), (4, to as u32), (8, new_state), (12, old_state)] {
        let _ = memory.write_u32(block + header + at, value);
    }
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
}

/// A plain NMHDR notification (LVN_MARQUEEBEGIN); the parent's answer.
fn notify_hdr(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return 0,
    };
    let size = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// Rows `runs` (half-open ranges, in order) selected. A virtual list
/// keeps them as ranges and tells its parent once, LVN_ODSTATECHANGED
/// from the first row to the last, as Windows does for more than one row
/// (one row: LVN_ITEMCHANGED, #765); another list row by row.
fn select_runs(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, runs: &[(usize, usize)]) {
    let (Some(&(first, _)), Some(&(_, end))) = (runs.first(), runs.last()) else { return };
    let virtual_list = with_list(ctx, hwnd, |list| list.items.is_virtual());
    if virtual_list && end - first > 1 {
        with_list(ctx, hwnd, |list| {
            if let Some((selected, count)) = list.items.selection_mut() {
                for &(start, stop) in runs {
                    selected.add(start, stop.min(count));
                }
            }
        });
        notify_od_state(ctx, memory, hwnd, (first, end - 1), LVIS_SELECTED, 0);
        invalidate_control(ctx, hwnd);
        return;
    }
    let wanted: Vec<_> = runs.iter().flat_map(|&(start, stop)| start..stop).map(|i| (i, LVIS_SELECTED, LVIS_SELECTED)).collect();
    set_states(ctx, memory, hwnd, &wanted);
}

/// The items Shift selects from the selection mark `mark` to `index`:
/// those between them in the report and list views, and in every view of
/// comctl32 version 6; in version 5's icon views those whose place is in
/// the rectangle the two items' cells span (#764, Wine's
/// LISTVIEW_SetGroupSelection). (#1058; Windows, lv1058.c, run
/// 50529942212: in rows of two, mark 1 and Shift+End or Shift+click on
/// the last of six selects 1 3 5 in version 5, 1 to 5 in version 6.)
/// Half-open runs, in order.
fn group_runs(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, mark: usize, index: usize) -> Vec<(usize, usize)> {
    let view = view_of(ctx, hwnd);
    let count = with_list(ctx, hwnd, |list| list.items.len());
    let (low, high) = (mark.min(index), mark.max(index).min(count.saturating_sub(1)));
    let version_6 = ctx.shared.borrow().uxtheme.themed;
    if view == LVS_REPORT || view == LVS_LIST || version_6 || low > high {
        return vec![(low, high + 1)];
    }
    let grid = grid_of(ctx, memory, hwnd);
    crate::win32::listselect::rectangle_runs(grid.per_row, count, mark, index)
}

/// Shift with a click or an arrow: the items from the selection mark to
/// `index` selected (the mark is `index` without one), the others
/// deselected unless `add` (Ctrl too); `index` takes the focus.
fn select_range(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, add: bool) {
    let Some(mark) = with_list(ctx, hwnd, |list| list.items.state(index).map(|_| *list.mark.get_or_insert(index))) else { return };
    let runs = group_runs(ctx, memory, hwnd, mark, index);
    if !add {
        clear_selection(ctx, memory, hwnd, |i| runs.iter().any(|&(s, e)| (s..e).contains(&i)));
    }
    select_runs(ctx, memory, hwnd, &runs);
    set_state(ctx, memory, hwnd, index, LVIS_FOCUSED, LVIS_FOCUSED);
}

/// Item `index` pressed with the left button and the keys of the
/// message's wParam (MK_CONTROL, MK_SHIFT), as Windows' list selects
/// (#743): Ctrl toggles it, Shift selects the range from the selection
/// mark, both add that range; without them it is selected alone, unless
/// it is selected already: then the selection stays until the button is
/// let go without a drag (true), so all of it can be dragged. An
/// LVS_SINGLESEL list selects the one item.
fn click_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, keys: u32) -> bool {
    let selected = with_list(ctx, hwnd, |list| list.items.state(index).unwrap_or(0) & LVIS_SELECTED != 0);
    let (ctrl, shift) = (keys & MK_CONTROL != 0, keys & MK_SHIFT != 0);
    if single_selection(ctx, hwnd) || !(ctrl || shift) {
        if selected {
            set_state(ctx, memory, hwnd, index, LVIS_FOCUSED, LVIS_FOCUSED);
            return !single_selection(ctx, hwnd);
        }
        set_selection(ctx, memory, hwnd, index);
    } else if ctrl && shift {
        select_range(ctx, memory, hwnd, index, true);
    } else if ctrl {
        set_state(ctx, memory, hwnd, index, if selected { 0 } else { LVIS_SELECTED } | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
        with_list(ctx, hwnd, |list| list.mark = Some(index));
    } else {
        select_range(ctx, memory, hwnd, index, false);
    }
    false
}

/// A key moved to item `index` (Space: on it), as Windows' list selects
/// (#743): alone without Shift or Ctrl (and in an LVS_SINGLESEL list);
/// Shift selects the range from the selection mark; Ctrl moves only the
/// focus, and Ctrl+Space toggles the item.
fn key_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, space: bool) {
    let (shift, ctrl) = {
        let shared = ctx.shared.borrow();
        (shared.gui.keys[0x10] & 0x80 != 0, shared.gui.keys[0x11] & 0x80 != 0)
    };
    if single_selection(ctx, hwnd) || !(shift || ctrl) {
        set_selection(ctx, memory, hwnd, index);
    } else if shift {
        select_range(ctx, memory, hwnd, index, false);
    } else {
        if space {
            let selected = with_list(ctx, hwnd, |list| list.items.state(index).unwrap_or(0) & LVIS_SELECTED != 0);
            set_state(ctx, memory, hwnd, index, if selected { 0 } else { LVIS_SELECTED }, LVIS_SELECTED);
            if !selected {
                with_list(ctx, hwnd, |list| list.mark = Some(index));
            }
        }
        set_state(ctx, memory, hwnd, index, LVIS_FOCUSED, LVIS_FOCUSED);
    }
    ensure_visible(ctx, hwnd, index);
}

/// LVM_SETITEMSTATE of every row (-1) of a virtual list, as Windows'
/// (Wine's test_ownerdata): selecting them all keeps one range of all
/// the rows (#765); clearing a state clears it from the rows that have
/// it. The parent hears of it once, of row -1 (uNewState the state set,
/// uOldState LVIS_SELECTED when a deselection took some, LVIS_FOCUSED
/// when the focus went); deselecting with nothing selected is TRUE and
/// silent. The focus on every row, or a selection of every row of an
/// LVS_SINGLESEL list, is FALSE; other states on every row too, as a
/// virtual list keeps them only for the rows that have one.
fn set_virtual_states(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, state: u32, mask: u32) -> u32 {
    let set = state & mask;
    if set & LVIS_FOCUSED != 0 || (set & LVIS_SELECTED != 0 && single_selection(ctx, hwnd)) || set & !LVIS_SELECTED != 0 {
        return 0;
    }
    let (old, notify) = with_list(ctx, hwnd, |list| {
        let had_selection = list.items.selected_count() > 0;
        let mut old = 0;
        for (i, s) in list.items.states() {
            let rest = s & !LVIS_SELECTED & mask;
            old |= rest;
            if rest != 0 {
                let selected = s & LVIS_SELECTED;
                list.items.set_state(i, (s & !mask) | selected);
            }
        }
        if let Some((selected, count)) = list.items.selection_mut() {
            if mask & LVIS_SELECTED != 0 {
                if set & LVIS_SELECTED != 0 {
                    selected.clear();
                    selected.add(0, count);
                } else {
                    selected.clear();
                    if had_selection {
                        old |= LVIS_SELECTED;
                    }
                }
            }
        }
        (old, set != 0 || old != 0)
    });
    if notify {
        list_notify(ctx, memory, hwnd, LVN_ITEMCHANGED, -1, set, old);
    }
    invalidate_control(ctx, hwnd);
    1
}

fn invalidate_control(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

fn client_size(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    ctx.shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|window| {
            let (l, t, r, b) = user::nc_insets(window);
            (window.width - l - r, window.height - t - b)
        })
        .unwrap_or((0, 0))
}

/// A small icon's size (SM_CXSMICON): the least a row is high, as
/// Windows makes it even without an image list.
const SMALL_ICON: i32 = 16;
/// LVM_GETITEMRECT's parts.
const LVIR_BOUNDS: u32 = 0;
const LVIR_ICON: u32 = 1;
const LVIR_LABEL: u32 = 2;
const LVIR_SELECTBOUNDS: u32 = 3;
/// LVHITTESTINFO's flags.
const LVHT_NOWHERE: u32 = 0x1;
const LVHT_ONITEMICON: u32 = 0x2;
const LVHT_ONITEMLABEL: u32 = 0x4;
const LVHT_ONITEMSTATEICON: u32 = 0x8;
const LVHT_ABOVE: u32 = 0x8;
const LVHT_BELOW: u32 = 0x10;
const LVHT_TORIGHT: u32 = 0x20;
const LVHT_TOLEFT: u32 = 0x40;
const LVS_EX_FULLROWSELECT: u32 = 0x20;
/// LVFINDINFO's flags: by lParam, by text (whole or its start), around
/// to the first item.
const LVFI_PARAM: u32 = 0x1;
const LVFI_STRING: u32 = 0x2;
const LVFI_PARTIAL: u32 = 0x8;
const LVFI_WRAP: u32 = 0x20;
/// LVM_SETCOLUMNWIDTH's widths that measure: the widest text, or the
/// header's (the last column: the rest of the list).
const LVSCW_AUTOSIZE: i32 = -1;
const LVSCW_AUTOSIZE_USEHEADER: i32 = -2;
/// What Windows adds to the widest text of an autosized column, and to
/// its header's text.
/// What LVSCW_AUTOSIZE adds to a subitem column's widest text, to the
/// first column's (`TRAILING_ITEM_PADDING`), and LVSCW_AUTOSIZE_USEHEADER
/// to the header's text; a list-mode item's label is its text and
/// `LIST_LABEL_PADDING` wide; a fitted column of comctl32 version 6 is no
/// narrower than `FITTED_MINIMUM`. Windows' (#886; LABELS guests, runs
/// 50394543470 and the one after it: in DejaVu Sans 16 a column fitted to
/// "nnnnn mm nnnnnn", 150 wide, is 158, to an empty subitem 12, to its
/// header 162; fitted to "x", 10 wide, 18 in version 5 and 25 in 6).
const TRAILING_LABEL_PADDING: i32 = 12;
const TRAILING_ITEM_PADDING: i32 = 8;
const TRAILING_HEADER_PADDING: i32 = 12;
const LIST_LABEL_PADDING: i32 = 12;
const FITTED_MINIMUM: i32 = 25;

/// The font a list view measures and draws its text in (#525): a
/// TrueType WM_SETFONT font (WinForms' Segoe UI 9) with its own face, as
/// GetTextExtentPoint32 measures it and ExtTextOut draws it; else OTW's
/// bitmap face, as before. The tree view's too.
pub(crate) struct ListFont {
    /// (To lay out text past the fonts', with the fonts linked to them.)
    ctx: ApiContext,
    handle: u32,
    truetype: Option<crate::win32::ttfont::Font>,
    /// Its text is DrawText's line (kerned, with the font's ligatures),
    /// drawn and measured so (`drawn`), not TextOut's.
    lines: bool,
}

impl ListFont {
    /// A window's font. A list view's and a header's text is DrawText's
    /// line in comctl32 version 6 (a program with the manifest for it)
    /// and TextOut's in version 5; a tree view's is TextOut's in both.
    ///
    /// Measured on Windows (#866, LABELS and LABELS6 guests, run
    /// 50367668728; "AVATAR To office" in DejaVu Sans 16: DrawTextW inks
    /// 127 pixels and DT_CALCRECT gives 128, TextOutW inks 135 and
    /// GetTextExtentPoint32W gives 136): a header item, a list view's
    /// column header, item and subitem ink 135 in version 5 and 127 in
    /// version 6; a tree item 135 in both, its text rectangle 136 and 4.
    pub(crate) fn of(ctx: &ApiContext, hwnd: u32) -> Self {
        let (handle, lines) = {
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(hwnd);
            let class = window.map_or("", |w| w.class.as_str());
            let lines = shared.uxtheme.themed && (class.eq_ignore_ascii_case("SysListView32") || class.eq_ignore_ascii_case("SysHeader32"));
            (window.map_or(0, |w| w.font), lines)
        };
        Self { lines, ..Self::of_handle(ctx, handle) }
    }

    /// The font `handle` names (a DC's, after custom drawing changed it).
    pub(crate) fn of_handle(ctx: &ApiContext, handle: u32) -> Self {
        let shared = ctx.shared.borrow();
        let truetype = if handle == 0 { None } else { crate::win32::ttfont::handle_font(&shared, handle) };
        Self { ctx: ctx.clone(), handle, truetype, lines: false }
    }

    /// The font with its text as DrawText draws and measures it: an icon,
    /// small icon or list view's labels in both versions of comctl32
    /// (#866, the same run: a small-icon item inks 127, and LVIR_LABEL is
    /// DT_CALCRECT's 128 and 4, a list-mode item's 128 and 12).
    pub(crate) fn drawn(self) -> Self {
        Self { lines: true, ..self }
    }

    /// The font with its text as TextOut draws it (`list_mode_label`).
    pub(crate) fn text_out(self) -> Self {
        Self { lines: false, ..self }
    }

    /// A list-mode item's label as comctl32 version 5 draws it in its
    /// label rectangle `label` wide: TextOut's line, cut with "..." when
    /// it is wider than DrawText's line of it, which the rectangle was
    /// made for, or than the rectangle less its margins. So a text the
    /// font kerns is always cut there, in a column however wide, to as
    /// many characters as fit with the dots, one at least.
    ///
    /// Windows, #890 (runs 50468562487 and 50469340782, DejaVu Sans 16):
    /// "AVATAR To office" (DT_CALCRECT 128, GetTextExtentPoint32W 136) is
    /// drawn as "AVATAR To of..." (124; "AVATAR To off..." is 130), in a
    /// column of 140 and of 300 alike, and as "AVATAR T..." (93) in one
    /// of 100; "AV" (21 and 22) as "A..." (26); "nnnnn mm nnnnnn", which
    /// no pair of kerns, whole. Version 6 draws DrawText's line whole.
    /// (A rectangle's margins are 4, `LIST_LABEL_MARGINS`.)
    pub(crate) fn list_mode_label(&self, text: &[u16], label: i32) -> Vec<u16> {
        list_mode_cut(text, self.line_width(text), label, |t| self.extent_width(t))
    }

    /// The font drawing as `other` does (a custom draw's font in the list
    /// `other` is of).
    pub(crate) fn like(self, other: &Self) -> Self {
        Self { lines: other.lines, ..self }
    }

    pub(crate) fn handle(&self) -> u32 {
        self.handle
    }

    /// Text's width as the font's text is drawn: DT_CALCRECT's for
    /// DrawText's lines (`lines`), else `extent_width`.
    pub(crate) fn width(&self, text: &[u16]) -> i32 {
        if self.lines {
            return self.line_width(text);
        }
        self.extent_width(text)
    }

    /// Text's width as DrawText's line (DT_CALCRECT's); a bitmap face's
    /// is `extent_width`.
    pub(crate) fn line_width(&self, text: &[u16]) -> i32 {
        match &self.truetype {
            Some(font) => crate::win32::gdi::draw_text_width_in(&self.ctx, self.handle, font, text),
            None => self.extent_width(text),
        }
    }

    /// Text's width, as GetTextExtentPoint32W measures it in the font:
    /// what it lacks in the fonts linked to it (#717). LVM_GETSTRINGWIDTH
    /// and LVSCW_AUTOSIZE's item widths are these in both versions of
    /// comctl32, whatever the items are drawn with (#866, the same run:
    /// 136, and a fitted column 144).
    pub(crate) fn extent_width(&self, text: &[u16]) -> i32 {
        match &self.truetype {
            Some(font) => crate::win32::ttfont::truetype_text_width(&self.ctx, self.handle, font, text),
            None => match self.face_line(text) {
                crate::win32::ttfont::FaceLine::Bytes(bytes) => user::text_width(&bytes),
                line => line.width(Self::face()),
            },
        }
    }

    /// The bitmap face text is drawn in without a TrueType font.
    pub(crate) fn face() -> &'static crate::win32::gfx::FontFace {
        crate::win32::gfx::pick_face(13, false)
    }

    /// Text laid out in the bitmap face (`face`).
    pub(crate) fn face_line(&self, text: &[u16]) -> crate::win32::ttfont::FaceLine {
        crate::win32::ttfont::FaceLine::new(&self.ctx, Self::face(), text)
    }

    /// The font's cell height (tmHeight).
    pub(crate) fn text_height(&self) -> i32 {
        self.truetype.as_ref().map_or(ROW_HEIGHT - 2, |font| font.text_metrics().height)
    }

    /// A row of the report, list and small icon views: the font's height
    /// or the small images', and a pixel, as Windows makes it (17 for
    /// Segoe UI 9). The bitmap face keeps OTW's 16, or the small
    /// images' height and a pixel when that is more (Windows' system
    /// font: rows of 17 with images of 16, 33 with images of 32;
    /// lv977.c, run 50496805347).
    fn row_height(&self, image: Option<(i32, i32)>) -> i32 {
        match &self.truetype {
            Some(_) => self.text_height().max(image.map_or(SMALL_ICON, |i| i.1)) + 1,
            None => ROW_HEIGHT.max(image.map_or(0, |i| i.1 + 1)),
        }
    }

    /// A tree view's item height as Windows makes it from its font
    /// (#533): the cell height, its external leading and 3 pixels, or
    /// the images' height (`image`) when taller, rounded down to an even
    /// height unless the tree is TVS_NONEVENHEIGHT (`even` false): 18 for
    /// Segoe UI 9, 16 for Tahoma 8. The bitmap face keeps OTW's 16.
    pub(crate) fn tree_item_height(&self, image: i32, even: bool) -> i32 {
        let text = match &self.truetype {
            Some(font) => {
                let tm = font.text_metrics();
                tm.height + tm.external_leading + 3
            }
            None => ROW_HEIGHT,
        };
        let height = text.max(image);
        if even { height & !1 } else { height }
    }

    /// The column header's height: the font's and a border.
    pub(crate) fn header_height(&self) -> i32 {
        match &self.truetype {
            Some(_) => self.text_height() + 4,
            None => HEADER_HEIGHT,
        }
    }

    /// Where text goes down in a cell `top`..`top + height`: in its
    /// middle (the bitmap face a pixel under a row's top, as before).
    pub(crate) fn text_top(&self, top: i32, height: i32) -> i32 {
        match &self.truetype {
            Some(_) => top + (height - self.text_height()) / 2,
            None => top + (height - ROW_HEIGHT) / 2 + 1,
        }
    }

    /// Text cut to `room` pixels with an ellipsis at its end when it is
    /// wider, as a column's text is (DrawText's DT_END_ELLIPSIS).
    pub(crate) fn fit(&self, text: &[u16], room: i32) -> Vec<u16> {
        ellipsize(text, room, |t| self.width(t))
    }
}

/// What a list-mode label's rectangle is wider than the room its text
/// has (#921; Windows, labels890.c, run 50481418143, columns set to 84
/// to 112 pixels: version 5 draws the longest cut whose
/// GetTextExtentPoint32W width is the column's less 4 at most, "AVATAR
/// T..." (93) from 97 and "AVATAR To..." (103) from 107; version 6 what
/// DT_END_ELLIPSIS makes of the text in the column less 4).
const LIST_LABEL_MARGINS: i32 = 4;

/// `ListFont::list_mode_label`'s rule: `text`, whose DrawText line is
/// `line` wide and whose pieces TextOut draws `extent` wide, in a label
/// rectangle `label` wide.
fn list_mode_cut(text: &[u16], line: i32, label: i32, extent: impl Fn(&[u16]) -> i32) -> Vec<u16> {
    let room = line.min(label - LIST_LABEL_MARGINS);
    if extent(text) <= room {
        return text.to_vec();
    }
    let dots = units("...");
    let dots_width = extent(&dots);
    let fits = |n: &usize| !(0xDC00..0xE000).contains(&text[*n]) && extent(&text[..*n]) + dots_width <= room;
    let first = (1..text.len()).find(|&n| !(0xDC00..0xE000).contains(&text[n])).unwrap_or(text.len());
    let kept = (1..text.len()).rev().find(fits).unwrap_or(first);
    [&text[..kept], &dots[..]].concat()
}

/// `text` as it fits in `room` pixels, measured by `width`: all of it,
/// or as much as fits before "...", or "..." alone (clipped where it is
/// drawn) when nothing does (DT_END_ELLIPSIS).
/// (Cut between characters: never inside a surrogate pair.)
fn ellipsize(text: &[u16], room: i32, width: impl Fn(&[u16]) -> i32) -> Vec<u16> {
    if width(text) <= room {
        return text.to_vec();
    }
    let dots = units("...");
    let dots_width = width(&dots);
    let kept = (0..text.len()).rev().filter(|&n| !(0xDC00..0xE000).contains(&text[n])).find(|&n| width(&text[..n]) + dots_width <= room).unwrap_or(0);
    [&text[..kept], &dots[..]].concat()
}

/// A text a list draws in its TrueType font after painting the rest:
/// where, clipped to what, in which colour.
pub(crate) struct ListText {
    pub(crate) x: i32,
    pub(crate) y: i32,
    /// UTF-16, drawn with the fonts linked to the list's (#717).
    pub(crate) text: Vec<u16>,
    pub(crate) clip: crate::win32::gfx::Rect,
    pub(crate) color: u32,
}

/// Draw the texts in the list's TrueType font with its face.
fn draw_list_texts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, font: &ListFont, texts: &[ListText]) {
    if texts.is_empty() {
        return;
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.font = font.handle;
    }
    for text in texts {
        let colour = crate::win32::gfx::rgb_to_colorref(text.color);
        if font.lines {
            crate::win32::gdi::draw_text_line(ctx, memory, hdc, text.x, text.y, &text.text, colour, Some(text.clip));
        } else {
            crate::win32::ttfont::draw_text_in(ctx, memory, hdc, text.x, text.y, &text.text, colour, Some(text.clip));
        }
    }
}

/// An item's parts, in the list's client coordinates (LVM_GETITEMRECT):
/// all of it, its image, its label, what is highlighted when it is
/// selected, and its checkbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ItemRects {
    bounds: crate::win32::gfx::Rect,
    icon: crate::win32::gfx::Rect,
    label: crate::win32::gfx::Rect,
    select: crate::win32::gfx::Rect,
    state: Option<crate::win32::gfx::Rect>,
    /// Where the label's text is (and its margins): what a hit test
    /// finds the label at.
    text: crate::win32::gfx::Rect,
}

impl ItemRects {
    fn part(&self, code: u32) -> Option<crate::win32::gfx::Rect> {
        Some(match code {
            LVIR_BOUNDS => self.bounds,
            LVIR_ICON => self.icon,
            LVIR_LABEL => self.label,
            LVIR_SELECTBOUNDS => self.select,
            _ => return None,
        })
    }

    /// What of the item (x, y) is on (LVHT_*), if any: its checkbox,
    /// its image or its label's text.
    fn hit(&self, x: i32, y: i32) -> Option<u32> {
        if self.state.is_some_and(|s| s.contains(x, y)) {
            Some(LVHT_ONITEMSTATEICON)
        } else if self.icon.contains(x, y) {
            Some(LVHT_ONITEMICON)
        } else if self.text.contains(x, y) {
            Some(LVHT_ONITEMLABEL)
        } else {
            None
        }
    }
}

/// What a report view's row is laid out with.
struct ReportLayout<'a> {
    header: i32,
    row_height: i32,
    columns: &'a [(Vec<u16>, i32)],
    /// The columns left to right, by index (the header's order, #605).
    order: Vec<usize>,
    /// Each column's format (LVCFMT_LEFT, LVCFMT_RIGHT, LVCFMT_CENTER,
    /// #606).
    formats: Vec<u32>,
    checkboxes: bool,
    image: Option<(i32, i32)>,
    /// The client's width (its scroll bars are the window's own, outside
    /// it: #881).
    list_width: i32,
    /// The pixels scrolled out at the left.
    left: i32,
}

/// The columns left to right (indices) and their formats, of `count`
/// columns: the header's (#605, #606), else in order and left-aligned.
fn column_order(ctx: &ApiContext, hwnd: u32, count: usize) -> (Vec<usize>, Vec<u32>) {
    let header = header_of(ctx, hwnd);
    let kept = (header != 0).then(|| crate::win32::header::with_header(ctx, header, |h| (h.order.clone(), h.items.iter().map(|i| i.fmt).collect::<Vec<_>>())));
    match kept {
        Some((order, formats)) if order.len() == count && formats.len() == count => (order, formats),
        _ => ((0..count).collect(), vec![0; count]),
    }
}

impl ReportLayout<'_> {
    /// The layout of `columns` in order and left-aligned.
    #[cfg(test)]
    fn in_order(header: i32, row_height: i32, columns: &[(Vec<u16>, i32)], list_width: i32) -> ReportLayout<'_> {
        ReportLayout { header, row_height, columns, order: (0..columns.len()).collect(), formats: vec![0; columns.len()], checkboxes: false, image: None, list_width, left: 0 }
    }

    /// Where column `sub` starts: the widths of those left of it.
    fn left_of(&self, sub: usize) -> i32 {
        self.order.iter().take_while(|&&index| index != sub).map(|&index| self.columns.get(index).map_or(0, |c| c.1)).sum::<i32>() - self.left
    }

    /// Where the first column ends: the label's room.
    fn first_end(&self) -> i32 {
        self.columns.first().map_or(self.list_width, |c| self.left_of(0) + c.1)
    }

    /// Row `row` (from the top one shown) whose label is `text_width`
    /// wide: a checkbox, the small image, then the label to the first
    /// column's end, highlighted as wide as its text and 4.
    fn item(&self, row: i32, text_width: i32) -> ItemRects {
        use crate::win32::gfx::Rect;
        let (y, height) = (self.header + row * self.row_height, self.row_height);
        // In the first column's cell, wherever it is (#605).
        let mut x = if self.columns.is_empty() { -self.left } else { self.left_of(0) } + 2;
        let state = self.checkboxes.then(|| Rect::sized(x, y + (height - 13) / 2, 13, 13));
        if self.checkboxes {
            x += 17;
        }
        let icon = match self.image {
            Some((width, _)) => {
                let icon = Rect::new(x, y, x + width, y + height);
                x += width + 2;
                icon
            }
            None => Rect::new(x, y, x, y + height),
        };
        let end = self.first_end();
        let label = Rect::new(x, y, end.max(x), y + height);
        let text = Rect::new(x, y, x + (text_width + 4).min((end - x).max(0)), y + height);
        let select = Rect::new(icon.left, y, text.right, y + height);
        let right = if self.columns.is_empty() { self.list_width } else { self.columns.iter().map(|c| c.1).sum() };
        ItemRects { bounds: Rect::new(-self.left, y, right - self.left, y + height), icon, label, select, state, text }
    }

    /// Column `sub`'s cell on row `row` (LVM_GETSUBITEMRECT).
    fn cell(&self, row: i32, sub: usize) -> Option<crate::win32::gfx::Rect> {
        let width = self.columns.get(sub)?.1;
        let left = self.left_of(sub);
        let y = self.header + row * self.row_height;
        Some(crate::win32::gfx::Rect::new(left, y, left + width, y + self.row_height))
    }

    /// The column at x, if any.
    fn column_at(&self, x: i32) -> Option<usize> {
        let mut left = -self.left;
        for &index in &self.order {
            let width = self.columns.get(index)?.1;
            if x >= left && x < left + width {
                return Some(index);
            }
            left += width;
        }
        None
    }

    /// Where subitem `sub`'s text `text` goes in its cell on row `row`
    /// (#606): by its column's format, left (6 in from the cell's left),
    /// right (6 in from its right) or in the middle, cut with an ellipsis
    /// to the room; the text shown, its left and its clip.
    fn subitem_text(&self, font: &ListFont, row: i32, sub: usize, text: &[u16]) -> Option<(i32, Vec<u16>, crate::win32::gfx::Rect)> {
        let cell = self.cell(row, sub)?;
        let clip = crate::win32::gfx::Rect::new(cell.left, cell.top, (cell.right - 2).min(self.list_width), cell.bottom);
        let room = cell.width() - 12;
        let format = if sub == 0 { 0 } else { self.formats.get(sub).copied().unwrap_or(0) & LVCFMT_JUSTIFYMASK };
        Some(match format {
            LVCFMT_RIGHT => {
                let shown = font.fit(text, room);
                (cell.right - 6 - font.width(&shown), shown, clip)
            }
            LVCFMT_CENTER => {
                let shown = font.fit(text, room);
                (cell.left + 6 + (room - font.width(&shown)) / 2, shown, clip)
            }
            _ => {
                let at = cell.left + 6;
                (at, font.fit(text, clip.right - at), clip)
            }
        })
    }
}

/// An item's parts in an icon view: in its cell `at` (a list view's), at
/// its point `point` (Windows' place of the item in large and small
/// icons: a large icon's image's top left, a small icon's cell's), with
/// its image (of an image list of `image` size, if there is one) and its
/// label: `label` is a large icon's label's box (its width and lines),
/// else its text's width; under the image in large icons, beside it
/// otherwise, `row` a line high.
///
/// Windows' (#918, #927, #976, #977; lvicon927.c, run 50481418143, the
/// system font, whose rows are 16):
/// * Large icons: the icon rectangle is the image and 8 either side (as
///   much as half the spacing `spacing` leaves beside the image, when
///   less: 16 26 of the image at 21 and a spacing of 10), 4 higher than
///   the image; the label's box is in the middle of the image 2 under
///   the icon, a line and a pixel high (lines of 16 when it breaks into
///   more); the item is both (13 0 29 4, 3 6 40 23 of a spacing of 43
///   with no image list; 13 0 61 36, 19 38 56 55 of 75 with images of
///   32).
/// * Small icons: the image at the point, as high as the cell, nothing
///   without an image list; the label its text and 4 right of it (0 0 16
///   17, 16 0 53 17 with images of 16; 0 0 0 16, 0 0 37 16 without).
/// * A list view: the item is its whole cell, the image at its left (as
///   wide as the image list's, nothing without one), the label the rest
///   (bounds 0 0 96 16, icon 0 0 0 16, label 0 0 96 16).
fn icon_item_rects(view: u32, at: crate::win32::gfx::Rect, point: (i32, i32), image: Option<(i32, i32)>, spacing: i32, label: (i32, i32), row: i32) -> ItemRects {
    use crate::win32::gfx::Rect;
    let (iw, ih) = image.unwrap_or((0, 0));
    if view == LVS_ICON {
        let margin = ((spacing - iw) / 2).min(8);
        let icon = Rect::new(point.0 - margin, point.1 - 2, point.0 + iw + margin, point.1 + ih + 2);
        // (Lines of 15 with the system font's rows of 16, and 2; one line
        // that does not wrap, LVS_NOLABELWRAP's, 15: Windows, lv977.c,
        // run 50496805347.)
        let (width, lines) = label;
        let height = if lines == 0 { row - 1 } else { lines * (row - 1) + 2 };
        let label = Rect::sized(point.0 + iw / 2 - width / 2, icon.bottom + 2, width, height);
        let bounds = icon.union(&label);
        return ItemRects { bounds, icon, label, select: bounds, state: None, text: label };
    }
    let text_width = label.0;
    if view == LVS_LIST {
        let icon = Rect::new(at.left, at.top, at.left + iw, at.bottom);
        let label = Rect::new(icon.right, at.top, at.right.max(icon.right), at.bottom);
        // (#886; Windows, LABELS guests, run 50394543470: a list-mode
        // label left to its text is the text and 12 wide.)
        let text = Rect::new(label.left, label.top, (label.left + text_width + LIST_LABEL_PADDING).min(label.right), label.bottom);
        return ItemRects { bounds: at, icon, label, select: at, state: None, text };
    }
    // (#886, the same run: LVIR_LABEL is its text and 4 wide in small
    // icons.)
    let icon = Rect::new(point.0, point.1, point.0 + iw, point.1 + at.height());
    let label = Rect::new(icon.right, point.1, icon.right + text_width + 4, point.1 + at.height());
    let select = icon.union(&label);
    ItemRects { bounds: select, icon, label, select, state: None, text: label }
}

/// Whether the list shows its header: in report view, or in every view
/// with LVS_EX_HEADERINALLVIEWS (#627); never with LVS_NOCOLUMNHEADER.
fn header_shown(ctx: &ApiContext, hwnd: u32) -> bool {
    let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
    let all_views = with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_HEADERINALLVIEWS != 0);
    style & LVS_NOCOLUMNHEADER == 0 && (view_of(ctx, hwnd) == LVS_REPORT || all_views)
}

fn header_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    if !header_shown(ctx, hwnd) {
        return 0;
    }
    // Its header's: taller with a filter row (HDS_FILTERBAR, #608).
    match header_of(ctx, hwnd) {
        0 => ListFont::of(ctx, hwnd).header_height(),
        header => crate::win32::header::layout_height(ctx, header),
    }
}

/// A row's height in report view: the font's, or the small images'.
fn row_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    let small = with_list(ctx, hwnd, |list| list.images[1]);
    ListFont::of(ctx, hwnd).row_height(list_image(ctx, small, -1).0)
}

/// The list's view: LVM_SETVIEW's, else its style's (LVS_TYPEMASK).
fn view_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
    let set = ctx.shared.borrow().gui.ext.find::<Controls>().and_then(|c| c.list_views.get(&hwnd)).and_then(|l| l.view);
    set.unwrap_or(style & 3)
}

/// An image list's size and image `index` (None when there is no such
/// list or image).
pub(crate) fn list_image(ctx: &ApiContext, list: u32, index: i32) -> (Option<(i32, i32)>, Option<crate::win32::icon::IconImage>) {
    let shared = ctx.shared.borrow();
    let Some(lists) = shared.ext.find::<crate::win32::commctrl::ImageLists>() else { return (None, None) };
    let Some(images) = lists.get(&list) else { return (None, None) };
    let image = usize::try_from(index).ok().and_then(|i| images.images.get(i).cloned());
    (Some((images.width, images.height)), image)
}

/// Where item `index` is in an icon view (LVS_ICON, LVS_SMALLICON,
/// LVS_LIST) whose cells are `cell` in size, `per_line` to a line: large
/// and small icons go left to right, then down (`down` false; with
/// LVS_ALIGNLEFT down, then right); a list goes down, then right.
fn icon_cell(index: usize, per_line: i32, down: bool, cell: (i32, i32)) -> crate::win32::gfx::Rect {
    let (index, per_line) = (index as i32, per_line.max(1));
    let (column, row) = if down { (index / per_line, index % per_line) } else { (index % per_line, index / per_line) };
    crate::win32::gfx::Rect::sized(column * cell.0, row * cell.1, cell.0, cell.1)
}

/// A spacing LVM_SETICONSPACING set (#918), if it is one: -1 asks for the
/// image list's again (and LVM_GETITEMSPACING answers 65535 for it).
fn set_spacing(kept: Option<i32>) -> Option<i32> {
    kept.filter(|&v| v > 0)
}

/// LVM_GETITEMSPACING's and LVM_SETICONSPACING's answer for `view`'s
/// cells `cell`: MAKELONG(cx, cy), 65535 for a large icons' spacing set
/// to -1 (Windows, lvicon927.c, run 50481418143: "65535 x 65535" after
/// -1 x -1, "60 x 65535" after 60 x -1).
fn icon_spacing_answer(ctx: &ApiContext, hwnd: u32, view: u32, cell: (i32, i32)) -> u32 {
    let kept = with_list(ctx, hwnd, |list| list.icon_spacing);
    let way = |kept: Option<i32>, cell: i32| if view == LVS_ICON && kept == Some(-1) { 0xFFFF } else { cell as u32 & 0xFFFF };
    way(kept.0, cell.0) | way(kept.1, cell.1) << 16
}

/// The cell size of an icon view: a large icon's spacing
/// (LVM_SETICONSPACING's, else its image list's images and
/// `ICON_SPACING`); a list view's column (LVM_SETCOLUMNWIDTH's or the
/// measured `column`, else its image, the widest label and 12,
/// `LIST_COLUMN` and the image at least); a small icon's the same
/// column, else `LIST_COLUMN` and the image (#976: Windows' small icons
/// are 96 apart with no image list, 112 with images of 16, 128 with 32,
/// whatever their labels); the last two a `row` of text high, or the
/// image and a pixel (17 with images of 16).
fn icon_cell_size(view: u32, image: Option<(i32, i32)>, widest: i32, row: i32, spacing: (Option<i32>, Option<i32>), column: Option<i32>) -> (i32, i32) {
    let (iw, ih) = image.unwrap_or((0, 0));
    if view == LVS_ICON {
        return (set_spacing(spacing.0).unwrap_or(iw + ICON_SPACING), set_spacing(spacing.1).unwrap_or(ih + ICON_SPACING));
    }
    let height = if image.is_some() { row.max(ih + 1) } else { row };
    if view == LVS_LIST {
        return (column.unwrap_or(iw + (widest + LIST_LABEL_PADDING).max(LIST_COLUMN)), height);
    }
    debug_assert!(view == LVS_SMALLICON);
    (column.unwrap_or(iw + LIST_COLUMN), height)
}

/// An icon view's items: their labels (asked of the parent when it keeps
/// them), images and states.
fn icon_items(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Vec<(Vec<u16>, i32, u32)> {
    let count = with_list(ctx, hwnd, |list| list.items.len());
    let mut items = Vec::new();
    for index in 0..count {
        let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else { break };
        let label = if item.is_callback(0) { display_text(ctx, memory, hwnd, index, 0) } else { item.texts.first().cloned().unwrap_or_default() };
        items.push((label, item.image, item.state));
    }
    items
}

/// How an icon view lays its items out: the cells, the images' size,
/// a label's height, the client's size and the image list it shows.
struct IconLayout {
    view: u32,
    cell: (i32, i32),
    /// Its image list's images (None without one).
    image: Option<(i32, i32)>,
    row: i32,
    size: (i32, i32),
    list: u32,
    /// Where the items start down: under the header when it is shown
    /// in this view (LVS_EX_HEADERINALLVIEWS, #627).
    top: i32,
    /// How far the view is scrolled (#898): the pixels of its items left
    /// of and above its client area.
    origin: (i32, i32),
    /// The items of a line, and whether the lines go down (a list view's
    /// columns, LVS_ALIGNLEFT's) or across (the rows of icons): where the
    /// items of a list view go, and large and small icons that have no
    /// place of their own (a virtual list's).
    per_line: i32,
    down: bool,
    /// Each large or small icon's place (#977), Windows' point of it
    /// (`ListItem::place`); None: its cell by its index.
    places: Vec<Option<(i32, i32)>>,
    /// Large icons' labels (#975), and the focused item, whose label
    /// shows all its lines while the list has the focus.
    boxes: Vec<LabelBox>,
    unfolded: Option<usize>,
    /// Version 6's small icons (#1066): whether the list has the Explorer
    /// theme, and its items' bounds' height (`small_icon_rows_v6`).
    v6: Option<(bool, i32)>,
}

/// Version 6's small icons (#1066): an item's bounds' height and the
/// rows' pitch for a font whose cells are `text` high (tmHeight) and
/// small images `image` high (0 without a list). A row is the text and
/// 4, or the image and 1; with the Explorer theme (SetWindowTheme
/// "Explorer") the bounds are the image alone when the image and 1 are
/// at least the text and 4, else the text and 4, and the rows a pixel
/// more. Windows Server 2022 and 2025 (`scripts/windows-oracle/
/// lv1066.c`, runs 50547136013 and 50548981909, fonts with cells of 12
/// to 32, images of 0 to 48): Segoe UI 9 (15) with images of 16 rows of
/// 19, bounds 19 high (Explorer: 20 and 19), with images of 32 33 and 33
/// (Explorer 33 and 32), with images of 18 19 and 19 (Explorer 19 and
/// 18); Tahoma 8 (13) with images of 16 17 and 17 (Explorer 17 and 16).
fn small_icon_rows_v6(text: i32, image: i32, explorer: bool) -> (i32, i32) {
    let text_room = text + 4;
    match explorer {
        true if image + 1 >= text_room => (image, image + 1),
        true => (text_room, text_room + 1),
        false => (text_room.max(image + 1), text_room.max(image + 1)),
    }
}

/// Version 6's small icons (#1087): the bounds' height and the rows'
/// pitch where the rows were measured with the Explorer theme or without
/// it (`measured`) and the list has it now or not (`explorer`). Windows
/// measures the rows when the list is made, at WM_SETFONT and at the
/// changes `measure_small_rows` names, not when the theme changes; the
/// bounds follow the theme at once, a pixel less than the rows with it.
/// Windows Server 2022 and 2025 (`scripts/windows-oracle/lv1066.c`
/// rounds lv1087, lv1087b and lv1087c, runs 50595958751, 50596318848
/// and 50596489553): a list in its own font (the icon title font,
/// Segoe UI 9, cell 15) made and then given the Explorer theme has rows
/// of 19 and bounds 18 high; WM_SETFONT of that font or of none measures
/// 20 and 19; given the theme after WM_SETFONT and losing it again, rows
/// of 20 and bounds 20.
fn small_icon_rows_now(text: i32, image: i32, measured: bool, explorer: bool) -> (i32, i32) {
    let pitch = small_icon_rows_v6(text, image, measured).1;
    (pitch - i32::from(explorer), pitch)
}

/// Measure version 6's small icons' rows again (#1087): with the theme
/// the list has now (`small_icon_rows_now`). Windows does at WM_SETFONT
/// (of any font, or none); LVM_SETIMAGELIST of small images of another
/// height than the last (not of another list of the same height, nor of
/// none) or of another state list (none too); LVS_EX_CHECKBOXES turned
/// on, and WM_THEMECHANGED while they are on; a change of view (the
/// style's or LVM_SETVIEW's); WM_SETTINGCHANGE of the icon title font
/// or of nothing named. Not at WM_THEMECHANGED itself, SetWindowTheme,
/// the normal list, other extended styles, WM_SIZE, items added or
/// arranged, LVM_SETICONSPACING, WM_SYSCOLORCHANGE or WM_SETTINGCHANGE
/// of other settings (runs 50596318848 and 50596489553, lv1087b and
/// lv1087c).
fn measure_small_rows(ctx: &ApiContext, hwnd: u32) {
    let explorer = explorer_themed(ctx, hwnd);
    with_list(ctx, hwnd, |list| list.small_rows.0 = explorer);
}

/// SystemParametersInfo's action for the icon title font, as
/// WM_SETTINGCHANGE names it.
const SPI_SETICONTITLELOGFONT: u32 = 0x0022;

/// Whether the list has the Explorer theme (SetWindowTheme(hwnd,
/// L"Explorer", ...)).
fn explorer_themed(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().uxtheme.window_names.get(&hwnd).and_then(|(app, _)| app.as_deref()).is_some_and(|app| app.eq_ignore_ascii_case("Explorer"))
}

impl IconLayout {
    /// The layout of a view whose labels are `widths` wide in its font.
    ///
    /// A list view's items go down its columns, as many as fit above
    /// its horizontal bar; with LVS_NOSCROLL one item in each column
    /// (bounds 96 0 192 16 for the second of 30). Large and small icons
    /// are each at a place of their own (`place_icons`).
    fn of(ctx: &ApiContext, hwnd: u32, view: u32, font: &ListFont, widths: &[i32]) -> Self {
        let (lists, scrolled, scrolled_across, spacing, column, places) = with_list(ctx, hwnd, |list| {
            let places = if matches!(view, LVS_ICON | LVS_SMALLICON) { list.items.kept.iter().map(|item| item.place).collect() } else { Vec::new() };
            (list.images, list.scrolled, list.scrolled_across, list.icon_spacing, list.list_column.or(list.measured_column), places)
        });
        let list = lists[if view == LVS_ICON { 0 } else { 1 }];
        let (image, _) = list_image(ctx, list, -1);
        let v6 = (view == LVS_SMALLICON && ctx.shared.borrow().uxtheme.themed).then(|| {
            let explorer = explorer_themed(ctx, hwnd);
            let measured = with_list(ctx, hwnd, |list| list.small_rows.0);
            (explorer, small_icon_rows_now(font.text_height(), image.map_or(0, |i| i.1), measured, explorer))
        });
        let row = match v6 {
            Some((_, (_, pitch))) => pitch,
            None => font.row_height(if view == LVS_ICON { None } else { image }),
        };
        let v6 = v6.map(|(explorer, (bounds, _))| (explorer, bounds));
        let cell = icon_cell_size(view, image, widths.iter().copied().max().unwrap_or(0), row, spacing, column);
        let top = header_height(ctx, hwnd);
        let (width, height) = client_size(ctx, hwnd);
        let style = list_style(ctx, hwnd);
        if view == LVS_LIST {
            // A list view's columns are as high as fit above its horizontal
            // bar, whether the bar is there or not (#898: 4 rows of 16 in a
            // client area 96 high, the fifth item in a second column; run
            // 50468784227).
            let reserved = if style & (user::WS_HSCROLL | LVS_NOSCROLL) == 0 { user::SCROLL_SIZE } else { 0 };
            let size = (width, height - top - reserved);
            let per_line = if style & LVS_NOSCROLL != 0 { 1 } else { (size.1 / cell.1.max(1)).max(1) };
            return Self { view, cell, image, row, size, list, top, origin: (scrolled * cell.0, 0), per_line, down: true, places, boxes: Vec::new(), unfolded: None, v6 };
        }
        let down = style & LVS_ALIGNLEFT != 0;
        let room = room_without_bars(ctx, hwnd);
        let per_line = slots_per_line(room, cell, down);
        let (boxes, unfolded) = if view == LVS_ICON {
            let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
            (label_boxes(ctx, hwnd, font), with_list(ctx, hwnd, |list| list.items.next(0, LVIS_FOCUSED)).filter(|_| focused))
        } else {
            (Vec::new(), None)
        };
        Self { view, cell, image, row, size: (width, height - top), list, top, origin: (scrolled_across, scrolled), per_line, down, places, boxes, unfolded, v6 }
    }

    /// A large icon's point in its cell `at`: its image's corner, in the
    /// middle of the cell 2 under its top (Windows' LVM_GETITEMPOSITION:
    /// 21,2 for a cell of 43 at 0,0); a small icon's is the cell's
    /// corner.
    fn point_in(&self, at: crate::win32::gfx::Rect) -> (i32, i32) {
        match self.view {
            LVS_ICON => (at.left + (self.cell.0 - self.image.map_or(0, |i| i.0)) / 2, at.top + 2),
            _ => (at.left, at.top),
        }
    }

    /// Item `index`'s point in the items' coordinates (before the view
    /// is scrolled): its place, else its cell's by its index.
    fn point(&self, index: usize) -> (i32, i32) {
        match self.places.get(index) {
            Some(Some(place)) => *place,
            _ => self.point_in(icon_cell(index, self.per_line, self.down, self.cell)),
        }
    }

    /// Item `index`'s cell in the items' coordinates.
    fn content_cell(&self, index: usize) -> crate::win32::gfx::Rect {
        if self.view == LVS_LIST {
            return icon_cell(index, self.per_line, self.down, self.cell);
        }
        let (x, y) = self.point(index);
        if self.view == LVS_ICON {
            return crate::win32::gfx::Rect::sized(x - (self.cell.0 - self.image.map_or(0, |i| i.0)) / 2, y - 2, self.cell.0, self.cell.1);
        }
        crate::win32::gfx::Rect::sized(x, y, self.cell.0, self.cell.1)
    }

    /// Item `index`'s cell where the view is scrolled to.
    fn cell_of(&self, index: usize) -> crate::win32::gfx::Rect {
        self.content_cell(index).offset(-self.origin.0, self.top - self.origin.1)
    }

    /// The columns `count` items of a list view take.
    fn columns(&self, count: usize) -> i32 {
        (count as i32 + self.per_line - 1) / self.per_line
    }

    /// Item `index`'s label `text_width` wide: a large icon's box, its
    /// width and lines (`label_box`; 0 lines: one that stays on one
    /// line), else its text's width.
    fn label(&self, index: usize, text_width: i32) -> (i32, i32) {
        if self.view != LVS_ICON {
            return (text_width, 1);
        }
        match self.boxes.get(index) {
            Some(label) => (label.width, if self.unfolded == Some(index) { label.lines } else { label.folded }),
            None => ((text_width + 4).min(self.cell.0.max(1)), 1),
        }
    }

    /// The lines item `index`'s label `text` is drawn on: a large icon's
    /// as it breaks (`label_box`; when not focused 2 at most, the last
    /// cut with "...", or the one line of words that do not break).
    fn label_lines(&self, index: usize, text: &[u16], font: &ListFont) -> Vec<Vec<u16>> {
        let Some(label) = self.boxes.get(index).filter(|label| self.view == LVS_ICON && label.lines > 1) else { return vec![text.to_vec()] };
        let room = label.width - 4;
        let width = |piece: &[u16]| if piece.is_empty() { 0 } else { font.line_width(piece) };
        if self.unfolded == Some(index) {
            return piece_lines(&width, text, room);
        }
        let mut lines = word_lines(&width, text, room);
        if lines.len() > label.folded as usize {
            let rest = lines.split_off(label.folded.max(1) as usize - 1).join(&u16::from(b' '));
            lines.push(font.fit(&rest, room));
        }
        lines
    }

    /// Item `index`'s parts, its label `text_width` wide, with its point
    /// at `point` (the items' coordinates).
    fn item_at(&self, index: usize, point: (i32, i32), text_width: i32) -> ItemRects {
        let at = if self.view == LVS_LIST { icon_cell(index, self.per_line, self.down, self.cell) } else { crate::win32::gfx::Rect::sized(point.0, point.1, self.cell.0, self.cell.1) };
        let rects = icon_item_rects(self.view, at, point, self.image, self.cell.0, self.label(index, text_width), self.row);
        let Some((explorer, height)) = self.v6 else { return rects };
        // Version 6's small icons (#1066; lv1066.c, run 50547136013): the
        // bounds 2 under the point, `small_icon_rows_v6` high; with the
        // Explorer theme the image's rectangle is 4 wider (20 for images
        // of 16, 4 with none), the label after it; without a list (and
        // not Explorer) all 2 right of the point. "One" in Segoe UI 9
        // with images of 16: bounds 0 2 42 21 (Explorer 0 2 46 21), icon 0
        // 2 16 21 (0 2 20 21); without images 2 2 28 21 (0 2 30 21).
        use crate::win32::gfx::Rect;
        let top = point.1 + 2;
        let iw = self.image.map_or(0, |i| i.0);
        let x = point.0 + if !explorer && self.image.is_none() { 2 } else { 0 };
        let icon = Rect::new(x, top, x + iw + if explorer { 4 } else { 0 }, top + height);
        let label = Rect::new(icon.right, top, icon.right + rects.label.width(), top + height);
        let bounds = icon.union(&label);
        ItemRects { bounds, icon, label, select: bounds, state: None, text: label }
    }

    /// The room item `index` at `point` takes among the cells, for where
    /// the others go: its bounds, in version 6's small icons where they
    /// would be without the 2 under the point (#1066; lv1066.c, run
    /// 50547136013: rows of 19 whose bounds are 19 high from 2, one item
    /// to a row).
    fn place_bounds(&self, index: usize, point: (i32, i32), text_width: i32) -> crate::win32::gfx::Rect {
        let bounds = self.item_at(index, point, text_width).bounds;
        if self.v6.is_some() { bounds.offset(0, -2) } else { bounds }
    }

    /// What a hit test finds item `index` by: its parts, but in version
    /// 6's small icons with the Explorer theme the image and label as
    /// without it, and down to the next row (#1066; lv1066.c, run
    /// 50547136013: Segoe UI 9, images of 16, the image 0..16 and the
    /// label 16..42 across, 2..22 down where the bounds are 0 2 46 21).
    fn hit_item(&self, index: usize, text_width: i32) -> ItemRects {
        let rects = self.item(index, text_width);
        let Some((true, _)) = self.v6 else { return rects };
        use crate::win32::gfx::Rect;
        let iw = self.image.map_or(0, |i| i.0);
        let (top, bottom) = (rects.bounds.top, rects.bounds.top + self.cell.1);
        let icon = Rect::new(rects.icon.left, top, rects.icon.left + iw, bottom);
        let text = Rect::new(icon.right, top, icon.right + rects.label.width(), bottom);
        ItemRects { icon, text, ..rects }
    }

    /// Item `index`'s parts in the items' coordinates.
    fn content_item(&self, index: usize, text_width: i32) -> ItemRects {
        self.item_at(index, self.point(index), text_width)
    }

    /// Where large or small icons whose labels are `widths` wide reach,
    /// in the items' coordinates: the left and top of the bounds furthest
    /// left and up, and 2 pixels past the right of the item furthest
    /// right and the bottom of the lowest (Windows: 30 small icons 16
    /// high, one to a row, give a vertical range of 0 to 481, run
    /// 50468784227; 12 large icons three to a row of 43, the last's label
    /// 43 wide, a view rectangle of 131 by 154, run 50481418143). None
    /// for no items.
    ///
    /// Version 6's small icons reach 4 past them (#1066; lv1066.c, run
    /// 50547136013: 8 items in rows of 19, the last's bounds ending at
    /// 154, LVM_GETVIEWRECT 0 0 55 158 and SB_VERT 0..157).
    fn extent(&self, widths: &[i32]) -> Option<(i32, i32, i32, i32)> {
        let past = if self.v6.is_some() { 4 } else { 2 };
        let mut extent: Option<(i32, i32, i32, i32)> = None;
        for (index, &width) in widths.iter().enumerate() {
            let b = self.content_item(index, width).bounds;
            extent = Some(match extent {
                None => (b.left, b.top, b.right + past, b.bottom + past),
                Some(e) => (e.0.min(b.left), e.1.min(b.top), e.2.max(b.right + past), e.3.max(b.bottom + past)),
            });
        }
        extent
    }

    /// Item `index`'s parts, its label `text_width` wide.
    fn item(&self, index: usize, text_width: i32) -> ItemRects {
        let rects = self.content_item(index, text_width);
        let (dx, dy) = (-self.origin.0, self.top - self.origin.1);
        ItemRects {
            bounds: rects.bounds.offset(dx, dy),
            icon: rects.icon.offset(dx, dy),
            label: rects.label.offset(dx, dy),
            select: rects.select.offset(dx, dy),
            state: rects.state.map(|s| s.offset(dx, dy)),
            text: rects.text.offset(dx, dy),
        }
    }

    /// Where item `index`'s image is drawn: inside its icon rectangle
    /// (large icons: at the item's point, 2 under the rectangle's top).
    fn image_at(&self, rects: &ItemRects) -> (i32, i32) {
        if self.view == LVS_ICON {
            let iw = self.image.map_or(0, |i| i.0);
            (rects.icon.left + (rects.icon.width() - iw) / 2, rects.icon.top + 2)
        } else {
            (rects.icon.left, rects.icon.top + (rects.icon.height() - self.image.map_or(0, |i| i.1)).max(0) / 2)
        }
    }
}

/// The list's client area as it would be without its scroll bars, under
/// its header.
fn room_without_bars(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let room = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| {
        let (l, t, r, b) = user::nc_insets_for(w.style & !(user::WS_VSCROLL | user::WS_HSCROLL), w.ex_style, false);
        (w.width - l - r, w.height - t - b)
    });
    (room.0, room.1 - header_height(ctx, hwnd))
}

/// How many cells of `cell` a line of a client area `room` holds: across
/// for rows, down with LVS_ALIGNLEFT (`down`).
fn slots_per_line(room: (i32, i32), cell: (i32, i32), down: bool) -> i32 {
    if down { room.1 / cell.1.max(1) } else { room.0 / cell.0.max(1) }.max(1)
}

/// Note the view the items are laid out in (#977): from large icons to
/// small ones or back the items take new places; leaving large icons
/// measures a list view's column again (#976: Windows' is then the small
/// images, the widest label and 12: 51 for a label of 39, 67 with
/// images of 16, where it was 96).
fn note_view(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    let Some(was) = with_list(ctx, hwnd, |list| list.shown_view.replace(view)) else { return };
    if was == view {
        return;
    }
    // (Version 6's small icons' rows are measured again, #1087.)
    measure_small_rows(ctx, hwnd);
    if was == LVS_ICON {
        let font = ListFont::of(ctx, hwnd);
        let widest = icon_widths(ctx, hwnd, &font).into_iter().max().unwrap_or(0);
        let small = with_list(ctx, hwnd, |list| list.images[1]);
        let image = list_image(ctx, small, -1).0.map_or(0, |i| i.0);
        with_list(ctx, hwnd, |list| list.measured_column = Some(image + widest + LIST_LABEL_PADDING));
    }
    if matches!((was, view), (LVS_ICON, LVS_SMALLICON) | (LVS_SMALLICON, LVS_ICON)) {
        with_list(ctx, hwnd, |list| {
            list.free_slot = 0;
            list.items.kept.iter_mut().for_each(|item| item.place = None);
        });
    }
}

/// Large and small icons take their places (#977; Windows, lvicon927.c,
/// run 50481418143, and lv977.c, run 50496805347). Each item keeps a
/// place of its own: an item added takes the first cell no item's bounds
/// overlap from the one after the last an item took (`free_slot`; from
/// the first after LVM_SETITEMPOSITION: two added after items were moved
/// go to the first two free cells), the cells as many to a line as the client area held when it
/// was added (`ListView::room`: 30 icons placed three to a row of 43 in
/// a client area 129 wide, one added after the view was made 300 wide
/// goes to the fourth cell of the sixth row of six, the first free from
/// cell 30; in columns, LVS_ALIGNLEFT, two to a column of 96 until the
/// horizontal bar leaves 79, then one), and the items stay where they
/// are when the view's size or the spacing changes, or another goes.
/// With LVS_AUTOARRANGE they are arranged (`arrange_icons`) each time.
/// A virtual list's items are at their cells by their index.
fn place_icons(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual() || list.items.len() == 0) {
        return;
    }
    if list_style(ctx, hwnd) & LVS_AUTOARRANGE != 0 {
        return arrange_icons(ctx, hwnd);
    }
    if with_list(ctx, hwnd, |list| list.items.kept.iter().all(|item| item.place.is_some())) {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let room = with_list(ctx, hwnd, |list| list.room).unwrap_or_else(|| {
        let (width, height) = client_size(ctx, hwnd);
        (width, height - layout.top)
    });
    let per_line = slots_per_line(room, layout.cell, layout.down);
    // The cells each item's bounds overlap.
    let mut taken = std::collections::HashSet::new();
    let take = |bounds: crate::win32::gfx::Rect, taken: &mut std::collections::HashSet<i64>| {
        if bounds.is_empty() {
            return;
        }
        let (cw, ch) = (layout.cell.0.max(1), layout.cell.1.max(1));
        let (columns, rows) = (bounds.left.div_euclid(cw).max(0)..=(bounds.right - 1).div_euclid(cw), bounds.top.div_euclid(ch).max(0)..=(bounds.bottom - 1).div_euclid(ch));
        for column in columns {
            for row in rows.clone() {
                let (along, across) = if layout.down { (row, column) } else { (column, row) };
                if along < per_line {
                    taken.insert(i64::from(across) * i64::from(per_line) + i64::from(along));
                }
            }
        }
    };
    for (index, place) in layout.places.iter().enumerate() {
        if let Some(point) = place {
            take(layout.place_bounds(index, *point, widths.get(index).copied().unwrap_or(0)), &mut taken);
        }
    }
    let mut next = with_list(ctx, hwnd, |list| list.free_slot);
    let mut placed = Vec::new();
    for (index, place) in layout.places.iter().enumerate() {
        if place.is_some() {
            continue;
        }
        let mut slot = next;
        while taken.contains(&slot) {
            slot += 1;
        }
        let point = layout.point_in(icon_cell(slot.min(i64::from(i32::MAX)) as usize, per_line, layout.down, layout.cell));
        take(layout.place_bounds(index, point, widths.get(index).copied().unwrap_or(0)), &mut taken);
        placed.push((index, point));
        next = slot + 1;
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = next;
        for (index, point) in placed {
            if let Some(item) = list.items.kept.get_mut(index) {
                item.place = Some(point);
            }
        }
    });
}

/// The items added take their places now, in the room the view has
/// (what Windows does when it is next asked where its items are:
/// LVM_GETITEMRECT, a hit test, the paint, ...).
fn settle_icons(ctx: &ApiContext, hwnd: u32) {
    note_view(ctx, hwnd);
    place_icons(ctx, hwnd);
    with_list(ctx, hwnd, |list| list.room = None);
}

/// The order large and small icons are arranged and snapped in (#977,
/// #989): by their points' rows, then x (with LVS_ALIGNLEFT by columns,
/// then y), those with no place yet last in the order of the items. A
/// large icon's row is its y divided by the cells' height, rounded toward
/// 0 (so -1 is in the first row with 0; Windows, lv977.c, run
/// 50496805347: points 21,2, 100,50, 3,4, -20,300, -1,-1, 96,152, 21,77
/// and 21,152 in rows of 75 go 4, 2, 0, 1, 6, 7, 5, 3, and in columns 4,
/// 0, 2, 3, 1, 6, 7, 5; lv989.c, run 50504499585: small icons at 0,0,
/// 96,0, 192,0, 96,2 go 0, 1, 3, 2), those at one point in the order of
/// the items.
fn icon_order(layout: &IconLayout) -> Vec<usize> {
    let mut order: Vec<usize> = (0..layout.places.len()).collect();
    let (cw, ch) = (layout.cell.0.max(1), layout.cell.1.max(1));
    order.sort_by_key(|index| match layout.places[*index] {
        Some((x, y)) if layout.down => (false, x / cw, y),
        Some((x, y)) => (false, y / ch, x),
        None => (true, 0, 0),
    });
    order
}

/// Large and small icons arranged (LVM_ARRANGE, LVS_AUTOARRANGE; #977):
/// in their cells one after another (`icon_order`), as many to a line as
/// the client area without its bars holds (Windows, lvicon927.c, run
/// 50481418143: two of 43 to a row of a client area 79 wide beside a bar
/// of 17). An item skips each cell that overlaps the one placed before
/// it where that one shows, scrolled by the origin (#989; Windows,
/// lv989.c, run 50504499585: with the origin at -28 large icons of 75
/// go to every other cell, 21, 171 and 321 in a row of five, and one
/// to a row of two; at -13 their bounds, 48 wide from 13, end short of
/// the next cell and nothing is skipped; small icons with the origin at
/// -50,-30 go every third row down; a label of 111 at -34, LVS_NOLABELWRAP,
/// sends the next item to the second row). (Under LVS_AUTOARRANGE an
/// item LVM_SETITEMPOSITION moves to 3,4 goes first, one moved to
/// -20,300 last.)
fn arrange_icons(ctx: &ApiContext, hwnd: u32) {
    let view = view_of(ctx, hwnd);
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let (dx, dy) = (-layout.origin.0, layout.top - layout.origin.1);
    let mut points = Vec::new();
    let (mut slot, mut before): (usize, Option<crate::win32::gfx::Rect>) = (0, None);
    for index in icon_order(&layout) {
        let cell = |slot: usize| icon_cell(slot, layout.per_line, layout.down, layout.cell);
        while before.is_some_and(|shown| !cell(slot).intersect(&shown).is_empty()) {
            slot += 1;
        }
        let point = layout.point_in(cell(slot));
        before = Some(layout.place_bounds(index, point, widths.get(index).copied().unwrap_or(0)).offset(dx, dy));
        points.push((index, point));
        slot += 1;
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = 0;
        for (index, point) in points {
            if let Some(item) = list.items.kept.get_mut(index) {
                item.place = Some(point);
            }
        }
    });
}

/// LVM_ARRANGE(LVA_SNAPTOGRID): each large or small icon goes to its
/// nearest cell, and one that finds the one before it (`icon_order`) in
/// its row there or further on goes to the cell after that one's
/// (#989; Windows, lv989.c, run 50504499585: cells of 43 from a point's
/// x less 21 and y less 2, half a cell or more rounding away from 0,
/// so 42,22 goes to 21,2 and 43,23 to 64,2, -5,-5 to -22,2; an item put
/// at 30,5 before items at 21,2 ... goes to 64,2, the one there to
/// 107,2 and the one there to 150,2, past the client area; with
/// LVS_ALIGNLEFT the items go by columns and still on across, so two
/// may share a cell). The bars stay as they were (`ListView::snapped`).
fn snap_icons(ctx: &ApiContext, hwnd: u32) {
    with_list(ctx, hwnd, |list| list.snapped = true);
    let view = view_of(ctx, hwnd);
    if !matches!(view, LVS_ICON | LVS_SMALLICON) || with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        return;
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let (cw, ch) = (layout.cell.0.max(1), layout.cell.1.max(1));
    let offset = layout.point_in(crate::win32::gfx::Rect::sized(0, 0, cw, ch));
    let nearest = |at: i32, size: i32| if at >= 0 { (at + size / 2) / size } else { (at - size / 2) / size } * size;
    let mut points: Vec<(usize, (i32, i32))> = Vec::new();
    for index in icon_order(&layout) {
        let (x, y) = layout.point(index);
        let mut point = (nearest(x - offset.0, cw) + offset.0, nearest(y - offset.1, ch) + offset.1);
        if let Some((_, before)) = points.last() {
            if before.1 == point.1 && point.0 <= before.0 {
                point.0 = before.0 + cw;
            }
        }
        points.push((index, point));
    }
    with_list(ctx, hwnd, |list| {
        list.free_slot = 0;
        for (index, point) in points {
            if let Some(item) = list.items.kept.get_mut(index) {
                item.place = Some(point);
            }
        }
    });
}

/// The item of an icon view whose cell (x, y) is in, if any.
fn icon_item_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, view: u32, x: i32, y: i32) -> Option<usize> {
    settle_icons(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    (0..widths.len()).find(|&i| layout.cell_of(i).contains(x, y))
}

/// A report view's layout, its columns `columns`.
fn report_layout<'a>(ctx: &ApiContext, hwnd: u32, columns: &'a [(Vec<u16>, i32)]) -> ReportLayout<'a> {
    let (ex_style, small, left) = with_list(ctx, hwnd, |list| (list.ex_style, list.images[1], list.left));
    let (list_width, _) = client_size(ctx, hwnd);
    let (order, formats) = column_order(ctx, hwnd, columns.len());
    ReportLayout {
        header: header_height(ctx, hwnd),
        row_height: row_height(ctx, hwnd),
        columns,
        order,
        formats,
        checkboxes: ex_style & LVS_EX_CHECKBOXES != 0,
        image: list_image(ctx, small, -1).0,
        list_width,
        left,
    }
}

/// Item `index`'s parts in the list's view (LVM_GETITEMRECT); None past
/// the items.
fn item_rects(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Option<ItemRects> {
    let view = view_of(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    if view != LVS_REPORT {
        settle_icons(ctx, hwnd);
        let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
        return widths.get(index).map(|&width| layout.item(index, width));
    }
    let (columns, top, total) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.top, list.items.len()));
    if index >= total {
        return None;
    }
    let label = display_text(ctx, memory, hwnd, index, 0);
    Some(report_layout(ctx, hwnd, &columns).item(index as i32 - top as i32, font.width(&label)))
}

/// LVM_HITTEST (`subitems` false) and LVM_SUBITEMHITTEST at (x, y): the
/// item there (-1 for none), its subitem and what of it is there
/// (LVHT_*). An item is hit on its checkbox, its image or its label's
/// text (a whole row with LVS_EX_FULLROWSELECT or LVS_OWNERDRAWFIXED); a subitem anywhere in
/// its cell.
fn hit_test(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32, subitems: bool) -> (i32, i32, u32) {
    let (width, height) = client_size(ctx, hwnd);
    let outside = if x < 0 { LVHT_TOLEFT } else if x >= width { LVHT_TORIGHT } else { 0 } | if y < 0 { LVHT_ABOVE } else if y >= height { LVHT_BELOW } else { 0 };
    if outside != 0 {
        return (-1, -1, outside);
    }
    let view = view_of(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    if view != LVS_REPORT {
        settle_icons(ctx, hwnd);
        let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
        return widths.iter().enumerate().find_map(|(i, &w)| layout.hit_item(i, w).hit(x, y).map(|flags| (i as i32, 0, flags))).unwrap_or((-1, -1, LVHT_NOWHERE));
    }
    let (columns, top, total) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.top, list.items.len()));
    let full_row = full_row(ctx, hwnd);
    let layout = report_layout(ctx, hwnd, &columns);
    if y < layout.header {
        return (-1, -1, LVHT_NOWHERE);
    }
    let row = (y - layout.header) / layout.row_height;
    let index = top + row as usize;
    if index >= total {
        return (-1, -1, LVHT_NOWHERE);
    }
    let rects = layout.item(row, font.width(&display_text(ctx, memory, hwnd, index, 0)));
    let in_row = rects.bounds.contains(x, y) || columns.is_empty() && x < layout.list_width;
    let column = layout.column_at(x);
    let flags = match (rects.hit(x, y), subitems) {
        (Some(flags), _) if column.unwrap_or(0) == 0 => Some(flags),
        _ if subitems && column.is_some() => Some(LVHT_ONITEMLABEL),
        _ if full_row && in_row => Some(LVHT_ONITEMLABEL),
        _ => None,
    };
    match flags {
        Some(flags) => (index as i32, column.unwrap_or(0) as i32, flags),
        None => (-1, -1, LVHT_NOWHERE),
    }
}

/// LVM_SETCOLUMNWIDTH's measured widths: LVSCW_AUTOSIZE, the widest
/// text of column `column` in the list's font (the first column's with
/// its checkbox and image) and the padding Windows adds;
/// LVSCW_AUTOSIZE_USEHEADER, that or the header's text and its padding,
/// or the last column the rest of the list. None for no such column.
fn autosize_width(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, column: usize, mode: i32) -> Option<i32> {
    let (columns, total, owner_data, top, ex_style, small) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.items.len(), list.items.is_virtual(), list.top, list.ex_style, list.images[1]));
    let title = &columns.get(column)?.0;
    let font = ListFont::of(ctx, hwnd);
    // (The header's text as GetTextExtentPoint32W measures it, in both
    // versions of comctl32: 136 and 12 for "AVATAR To office", #886.)
    let header = font.extent_width(title) + TRAILING_HEADER_PADDING;
    // The last column left to right (#605): the rest of the list, of its
    // window's width (#886: 205 in a list 205 wide whose border leaves a
    // client area of 203, 165 after a column of 40).
    let (order, _) = column_order(ctx, hwnd, columns.len());
    if mode == LVSCW_AUTOSIZE_USEHEADER && order.last() == Some(&column) {
        let left: i32 = order.iter().take_while(|&&i| i != column).map(|&i| columns[i].1).sum();
        let window = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.width);
        return Some((window - left).max(header));
    }
    // A virtual list measures the rows shown: the others are its owner's.
    let rows = if owner_data { top..(top + visible_rows(ctx, hwnd)).min(total) } else { 0..total };
    let mut widest = rows.map(|i| font.extent_width(&display_text(ctx, memory, hwnd, i, column))).max().unwrap_or(0);
    if column == 0 {
        if let (Some((width, _)), _) = list_image(ctx, small, -1) {
            widest += width + 2;
        }
        if ex_style & LVS_EX_CHECKBOXES != 0 {
            widest += 17;
        }
    }
    let mut width = widest + if column == 0 { TRAILING_ITEM_PADDING } else { TRAILING_LABEL_PADDING };
    if ctx.shared.borrow().uxtheme.themed {
        width = width.max(FITTED_MINIMUM);
    }
    Some(if mode == LVSCW_AUTOSIZE_USEHEADER { width.max(header) } else { width })
}

/// How the list's view lays its items out, for the keys and Shift's
/// rectangle (#764): the report view's rows shown and first row; an icon
/// view's grid, items across and rows shown; the list view's items down a
/// column and columns shown.
fn grid_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> crate::win32::listselect::Grid {
    use crate::win32::listselect::Grid;
    let view = view_of(ctx, hwnd);
    let (count, top) = with_list(ctx, hwnd, |list| (list.items.len(), list.top));
    if view == LVS_REPORT {
        return Grid { view, count, per_row: 1, per_column: visible_rows(ctx, hwnd), top };
    }
    let font = ListFont::of(ctx, hwnd);
    let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    // (Icons in columns, LVS_ALIGNLEFT, move as a list view's items do.)
    let lines = layout.per_line as usize;
    if layout.down {
        return Grid { view: LVS_LIST, count, per_row: (layout.size.0 / layout.cell.0.max(1)).max(1) as usize, per_column: lines, top: 0 };
    }
    Grid { view, count, per_row: lines, per_column: (layout.size.1 / layout.cell.1.max(1)).max(1) as usize, top: 0 }
}

fn visible_rows(ctx: &ApiContext, hwnd: u32) -> usize {
    let (_, height) = client_size(ctx, hwnd);
    ((height - header_height(ctx, hwnd)) / row_height(ctx, hwnd)).max(1) as usize
}

fn ensure_visible(ctx: &ApiContext, hwnd: u32, index: usize) {
    if view_of(ctx, hwnd) != LVS_REPORT {
        // (When the bars next follow the list: `sync_list_scroll`.)
        with_list(ctx, hwnd, |list| list.reveal = Some(index));
        return;
    }
    let rows = visible_rows(ctx, hwnd);
    with_list(ctx, hwnd, |list| {
        if index < list.top {
            list.top = index;
        } else if index >= list.top + rows {
            list.top = index + 1 - rows;
        }
    });
}

/// Draw a checkbox in `check` (13 pixels square), ticked or not: a list
/// item's (LVS_EX_CHECKBOXES), a header item's (HDF_CHECKBOX, #608).
pub(crate) fn paint_checkbox(p: &mut user::Painter<'_>, check: crate::win32::gfx::Rect, ticked: bool) {
    p.fill(check, 0xFFFFFF);
    p.sunken(check);
    if ticked {
        let (cx, cy) = (check.left + 3, check.top + 5);
        for i in 0..3 {
            p.vline(cx + i, cy + i, cy + 3 + i, 0x000000);
        }
        for i in 0..4 {
            p.vline(cx + 3 + i, cy + 1 - i, cy + 4 - i, 0x000000);
        }
    }
}

/// Draw an image list's image with its top left at (x, y).
pub(crate) fn paint_image(p: &mut user::Painter<'_>, x: i32, y: i32, image: &crate::win32::icon::IconImage) {
    // (Not reflected in a mirrored window: at the mirror image of its
    // place, as an image list draws it there, #821.)
    let x = p.place(x, image.width);
    p.unmirrored(|p| {
        for row in 0..image.height {
            for column in 0..image.width {
                if let Some(colour) = image.pixels[(row * image.width + column) as usize] {
                    p.pixel(x + column, y + row, colour);
                }
            }
        }
    });
}

/// Draw a list's texts: in its TrueType font with that face, or in the
/// bitmap face through the painter, each clipped to its cell.
pub(crate) fn draw_texts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, font: &ListFont, texts: &[ListText]) {
    if font.truetype.is_some() {
        return draw_list_texts(ctx, memory, hdc, font, texts);
    }
    // Laid out in the face first, what it lacks linked (#717).
    let lines: Vec<crate::win32::ttfont::FaceLine> = texts.iter().map(|text| font.face_line(&text.text)).collect();
    let face = ListFont::face();
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        for (text, line) in texts.iter().zip(&lines) {
            let narrowed = p.clip.intersect_rect(&p.device(text.clip));
            let saved = std::mem::replace(&mut p.clip, narrowed);
            p.line_in(face, text.x, text.y, line, text.color);
            p.clip = saved;
        }
    });
}

/// An icon view's labels: each in its label's rectangle, a little in
/// from its left, in the middle (#525).
fn icon_texts(font: &ListFont, items: &[(Vec<Vec<u16>>, ItemRects, bool)], focused: bool) -> Vec<ListText> {
    use crate::win32::gdi::sys_color;
    // (A label on more lines than one: a line each 15 pixels with the
    // system font, the first where one line's would be.)
    let pitch = font.row_height(None) - 1;
    let mut texts = Vec::new();
    for (lines, rects, selected) in items {
        let color = if *selected && focused { sys_color(14) } else { sys_color(8) };
        let at = rects.label;
        let first = if lines.len() > 1 { font.text_top(at.top, pitch + 2) } else { font.text_top(at.top, at.height()) };
        for (n, line) in lines.iter().enumerate() {
            texts.push(ListText { x: at.left + 2, y: first + n as i32 * pitch, text: line.clone(), clip: at, color });
        }
    }
    texts
}

/// The font and the text an icon, small-icon or list view's item is
/// labelled with in a label rectangle `width` wide: DrawText's line of
/// its text, but in comctl32 version 5's list view TextOut's, cut
/// (`ListFont::list_mode_label`). Version 6's list view cuts DrawText's
/// line as DT_END_ELLIPSIS does, to the rectangle less 4 (#921; Windows,
/// labels890.c, run 50481418143: "AVATAR To office" in a column of 93
/// to 99 is "AVATAR T...", what DrawText's ellipsis makes of it in 89
/// to 95).
fn item_label(font: ListFont, view: u32, themed: bool, text: &[u16], width: i32) -> (ListFont, Vec<u16>) {
    if view == LVS_LIST && !themed {
        let font = font.text_out();
        let label = font.list_mode_label(text, width);
        return (font, label);
    }
    if view == LVS_LIST {
        let label = ellipsize(text, width - LIST_LABEL_MARGINS, |t| font.line_width(t));
        return (font, label);
    }
    (font, text.to_vec())
}

/// A report view's texts: each column's title, and each row's label and
/// subitems, cut with an ellipsis to their column and clipped to it
/// (#525). `shown` are the rows from the top one shown; the titles only
/// when `titles` (a list without its header window).
#[cfg(test)]
fn report_texts(layout: &ReportLayout<'_>, font: &ListFont, shown: &[ListItem], focused: bool, titles: bool) -> Vec<ListText> {
    let mut texts = if titles { title_texts(layout, font) } else { Vec::new() };
    for (row, item) in shown.iter().enumerate() {
        for index in 0..layout.columns.len().max(1) {
            let highlighted = index == 0 && focused && item.state & LVIS_SELECTED != 0;
            texts.extend(cell_text(layout, font, row as i32, item, index, highlighted, None));
        }
    }
    texts
}

/// The column titles a list without its header window draws itself.
fn title_texts(layout: &ReportLayout<'_>, font: &ListFont) -> Vec<ListText> {
    use crate::win32::{gdi::sys_color, gfx::Rect};
    let mut texts = Vec::new();
    if layout.header > 0 {
        let mut x = -layout.left;
        for &index in &layout.order {
            let (title, width) = &layout.columns[index];
            let clip = Rect::new(x, 0, (x + width - 4).min(layout.list_width), layout.header);
            texts.push(ListText { x: x + 5, y: font.text_top(0, layout.header), text: font.fit(title, clip.right - (x + 5)), clip, color: sys_color(18) });
            x += width;
        }
    }
    texts
}

/// Row `row`'s text in column `sub` (the label in the first, #525), in
/// `font`, cut with an ellipsis to its cell and placed by its column's
/// format (#605, #606); in `colour`, else the window's text colour; in
/// the highlight's when `highlighted` (a selected label in the list's
/// focus, each cell of a full-row-select row, #620).
fn cell_text(layout: &ReportLayout<'_>, font: &ListFont, row: i32, item: &ListItem, sub: usize, highlighted: bool, colour: Option<u32>) -> Option<ListText> {
    use crate::win32::{gdi::sys_color, gfx::Rect};
    let row_height = layout.row_height;
    let color = if highlighted { sys_color(14) } else { colour.unwrap_or(sys_color(8)) };
    if sub == 0 {
        let label = item.texts.first().cloned().unwrap_or_default();
        let rects = layout.item(row, font.width(&label));
        let y = rects.bounds.top;
        let clip = Rect::new(rects.label.left, y, (layout.first_end() - 2).min(layout.list_width), y + row_height);
        let at = rects.label.left + 2;
        return Some(ListText { x: at, y: font.text_top(y, row_height), text: font.fit(&label, clip.right - at), clip, color });
    }
    let text = item.texts.get(sub)?;
    let (at, text, clip) = layout.subitem_text(font, row, sub, text)?;
    Some(ListText { x: at, y: font.text_top(clip.top, row_height), text, clip, color })
}

/// An icon view (LVS_ICON, LVS_SMALLICON, LVS_LIST): each item in its
/// cell, its image from the normal (large icons) or small image list and
/// its label beside it, or under it for large icons; selected labels
/// highlighted. WinForms' ListView with an ImageList (#171). Custom-drawn
/// as the report view is, item by item (#609).
fn paint_icons(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, view: u32) {
    use crate::win32::{
        gdi::sys_color,
        gfx::Rect,
        header::{dc_font_colour, CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDIS_SELECTED, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT},
    };
    settle_icons(ctx, hwnd);
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let (width, height) = client_size(ctx, hwnd);
    // (An icon view's labels are DrawText's lines in both versions; but
    // version 5 draws a list-mode item's as TextOut's, cut to the room
    // DrawText's line would take: `ListFont::list_mode_label`.)
    let font = ListFont::of(ctx, hwnd).drawn();
    let themed = ctx.shared.borrow().uxtheme.themed;
    let items = icon_items(ctx, memory, hwnd);
    let widths: Vec<i32> = items.iter().map(|(label, ..)| font.width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    // The items whose cells are in the window: index, label, parts,
    // state, lParam, image.
    let lparams: Vec<u32> = with_list(ctx, hwnd, |list| (0..items.len()).map(|i| list.items.get(i).map_or(0, |item| item.lparam)).collect());
    let mut shown = Vec::new();
    for (index, (label, image, state)) in items.into_iter().enumerate() {
        let at = layout.cell_of(index);
        if at.top >= height || at.left >= width || at.bottom <= 0 || at.right <= 0 {
            continue;
        }
        let image = list_image(ctx, layout.list, image).1;
        shown.push((index, label, layout.item(index, widths[index]), state, lparams.get(index).copied().unwrap_or(0), image));
    }
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let show_always = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_SHOWSELALWAYS != 0);
    let (background, list_colours) = with_list(ctx, hwnd, |list| (list.bk_colour, (list.text_colour.unwrap_or(CLR_DEFAULT), list.text_bk_colour.unwrap_or(CLR_DEFAULT))));
    let client = Rect::new(0, 0, width, height);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| match background {
            Some(CLR_NONE) => {}
            Some(colour) => p.fill(client, custom_colour(colour).unwrap_or(sys_color(5))),
            None => p.fill(client, sys_color(5)),
        });
    }
    let draw = ListDraw::begin(ctx, memory, hwnd, hdc);
    let flags = draw.as_ref().map_or(0, |d| d.ask(ctx, memory, CDDS_PREPAINT, client, (0, 0, 0), 0));
    if flags & CDRF_SKIPDEFAULT == 0 {
        for (index, label, rects, state, lparam, image) in &shown {
            let mut selected = state & LVIS_SELECTED != 0;
            let cd_state = if selected { CDIS_SELECTED } else { 0 } | if state & LVIS_FOCUSED != 0 && focused { CDIS_FOCUS } else { 0 };
            let spec = (*index as u32, cd_state, *lparam);
            let item_flags = match &draw {
                Some(d) if flags & CDRF_NOTIFYITEMDRAW != 0 => {
                    d.reset(memory);
                    dc_font_colour(ctx, hdc, Some((font.handle(), sys_color(8))));
                    let answer = d.ask(ctx, memory, CDDS_ITEMPREPAINT, rects.bounds, spec, 0);
                    // CDIS_SELECTED cleared by the parent: no highlight
                    // (#620).
                    selected = d.state(memory) & CDIS_SELECTED != 0;
                    answer
                }
                _ => 0,
            };
            if item_flags & CDRF_SKIPDEFAULT != 0 {
                continue;
            }
            let item_font = if item_flags & CDRF_NEWFONT != 0 { ListFont::of_handle(ctx, dc_font_colour(ctx, hdc, None).0).like(&font) } else { ListFont::of(ctx, hwnd).drawn() };
            let (text, text_bk) = match &draw {
                Some(d) if flags & CDRF_NOTIFYITEMDRAW != 0 => d.colours(memory),
                _ => list_colours,
            };
            let (text, text_bk) = (custom_colour(text), custom_colour(text_bk));
            let image_at = layout.image_at(rects);
            {
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| {
                    if let Some(image) = image {
                        paint_image(p, image_at.0, image_at.1, image);
                    }
                    if let Some(colour) = selection_colour(focused, show_always).filter(|_| selected) {
                        p.fill(rects.text, colour);
                    } else if let Some(colour) = text_bk {
                        p.fill(rects.text, colour);
                    }
                });
            }
            let (item_font, label) = item_label(item_font, view, themed, label, rects.label.width());
            let lines = layout.label_lines(*index, &label, &item_font);
            let mut texts = icon_texts(&item_font, &[(lines, *rects, selected)], focused);
            if let Some(colour) = text.filter(|_| !(selected && focused)) {
                texts.iter_mut().for_each(|t| t.color = colour);
            }
            draw_texts(ctx, memory, hwnd, hdc, &item_font, &texts);
            if item_flags & CDRF_NOTIFYPOSTPAINT != 0 {
                if let Some(d) = &draw {
                    d.ask(ctx, memory, CDDS_ITEMPOSTPAINT, rects.bounds, spec, 0);
                }
            }
        }
    }
    if let Some(d) = draw {
        if flags & CDRF_NOTIFYPOSTPAINT != 0 {
            d.ask(ctx, memory, CDDS_POSTPAINT, client, (0, 0, 0), 0);
        }
        d.end(ctx);
    }
    paint_marquee(ctx, hwnd);
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// NMLVCUSTOMDRAW (#609): NMCUSTOMDRAW (NMHDR, dwDrawStage, hdc, rc,
/// dwItemSpec, uItemState, lItemlParam), clrText, clrTextBk, iSubItem,
/// dwItemType, clrFace, iIconEffect, iIconPhase, iPartId, iStateId,
/// rcText, uAlign.
pub(crate) const NMLVCUSTOMDRAW: crate::win32::x64::Layout = {
    use crate::win32::x64::F;
    crate::win32::x64::Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::P, F::A(4), F::P, F::D, F::P, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::A(4), F::D])
};
const NMLV_TEXT: usize = 10;
const NMLV_TEXTBK: usize = 11;
const NMLV_SUBITEM: usize = 12;
const NMLV_RCTEXT: usize = 19;
/// A stage's subitem bit (CDDS_ITEMPREPAINT | CDDS_SUBITEM).
const CDDS_SUBITEM: u32 = 0x20000;
/// At the item stage: ask for each subitem (one value with
/// CDRF_NOTIFYITEMDRAW).
const CDRF_NOTIFYSUBITEMDRAW: u32 = 0x20;
const CDIS_FOCUS: u32 = 0x10;
/// The colours "none" (transparent) and "the default".
const CLR_NONE: u32 = 0xFFFF_FFFF;
const CLR_DEFAULT: u32 = 0xFF00_0000;

/// One paint's custom drawing of a list (#609): the parent is asked with
/// an NMLVCUSTOMDRAW in the list's DC. Windows keeps one structure for an
/// item's notifications: colours the parent gives one subitem stay for
/// the next unless it gives others, and an item starts from the list's
/// own (LVM_SETTEXTCOLOR, LVM_SETTEXTBKCOLOR).
struct ListDraw {
    hwnd: u32,
    parent: u32,
    id: u32,
    hdc: u32,
    block: u32,
    /// The list's text and text background colours (COLORREFs).
    colours: (u32, u32),
}

impl ListDraw {
    fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) -> Option<Self> {
        let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id))?;
        if parent == 0 {
            return None;
        }
        let size = NMLVCUSTOMDRAW.size(memory.ptr_size() == 8);
        let block = user::scratch(ctx, size);
        if block == 0 {
            return None;
        }
        let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
        let colours = with_list(ctx, hwnd, |list| (list.text_colour.unwrap_or(CLR_DEFAULT), list.text_bk_colour.unwrap_or(CLR_DEFAULT)));
        Some(Self { hwnd, parent, id, hdc, block, colours })
    }

    fn view(&self, memory: &dyn GuestMemory) -> crate::win32::x64::View {
        crate::win32::x64::View::new(memory, &NMLVCUSTOMDRAW, self.block)
    }

    /// Start an item: its colours the list's again.
    fn reset(&self, memory: &mut dyn GuestMemory) {
        let view = self.view(memory);
        view.set(memory, NMLV_TEXT, self.colours.0);
        view.set(memory, NMLV_TEXTBK, self.colours.1);
    }

    /// Ask the parent at `stage` of `rect`, item `item` (its index,
    /// CDIS_* state and lParam), subitem `sub`; its answer (CDRF_*).
    fn ask(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: crate::win32::gfx::Rect, item: (u32, u32, u32), sub: u32) -> u32 {
        use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NM_CUSTOMDRAW};
        let view = self.view(memory);
        for (field, value) in [(0, self.hwnd), (1, self.id), (2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, self.hdc), (NMCD_ITEM, item.0), (NMCD_STATE, item.1), (NMCD_LPARAM, item.2), (NMLV_SUBITEM, sub)] {
            view.set(memory, field, value);
        }
        let _ = crate::win32::gdi::write_rect(memory, view.at(NMCD_RECT), rect);
        let _ = crate::win32::gdi::write_rect(memory, view.at(NMLV_RCTEXT), if stage & CDDS_ITEM != 0 { rect } else { crate::win32::gfx::Rect::new(0, 0, 0, 0) });
        user::send(ctx, memory, self.parent, WM_NOTIFY, self.id, self.block)
    }

    /// The item's state (CDIS_*) as the parent left it (#620).
    fn state(&self, memory: &mut dyn GuestMemory) -> u32 {
        self.view(memory).get32(memory, crate::win32::header::NMCD_STATE)
    }

    /// The text and text background colours as they are now (COLORREFs).
    fn colours(&self, memory: &mut dyn GuestMemory) -> (u32, u32) {
        let view = self.view(memory);
        (view.get32(memory, NMLV_TEXT), view.get32(memory, NMLV_TEXTBK))
    }

    fn end(self, ctx: &ApiContext) {
        user::free_scratch(ctx, self.block);
    }
}

const CDDS_ITEM: u32 = crate::win32::header::CDDS_ITEM;

/// A COLORREF a list draws in, as Rgb; None for CLR_NONE and
/// CLR_DEFAULT (the list's own).
fn custom_colour(colorref: u32) -> Option<u32> {
    (colorref & 0xFF00_0000 == 0).then(|| crate::win32::gfx::colorref_to_rgb(colorref))
}

/// The list shows its selection when it has not the focus too.
const LVS_SHOWSELALWAYS: u32 = 0x8;

/// What a selected item is highlighted with (#620): the highlight colour
/// when the list has the focus; else the button face's with
/// LVS_SHOWSELALWAYS, nothing without, as Windows draws it.
fn selection_colour(focused: bool, show_always: bool) -> Option<u32> {
    use crate::win32::gdi::sys_color;
    if focused {
        Some(sys_color(13))
    } else {
        show_always.then(|| sys_color(15))
    }
}

/// What a report view's cell of a row is highlighted with, if anything
/// (#620): a selected row's label (`first`), and with
/// LVS_EX_FULLROWSELECT each of its cells (`selection_colour`).
/// `selected` is the row's CDIS_SELECTED as the parent's custom drawing
/// left it.
fn row_highlight(first: bool, full_row: bool, selected: bool, focused: bool, show_always: bool) -> Option<u32> {
    if selected && (first || full_row) { selection_colour(focused, show_always) } else { None }
}

/// The report view: the column titles of a list without its header
/// window, then each row shown, column by column in the header's order:
/// the first column's checkbox, small image and label (highlighted when
/// selected), the others' subitems.
///
/// The parent custom-draws it as on Windows (NM_CUSTOMDRAW with an
/// NMLVCUSTOMDRAW, #609): the whole first (CDDS_PREPAINT); answered
/// CDRF_NOTIFYITEMDRAW, each row (CDDS_ITEMPREPAINT: its index, bounds,
/// state and lParam), which it may draw itself (CDRF_SKIPDEFAULT) or in
/// its colours (clrText, clrTextBk) and font (CDRF_NEWFONT: the DC's);
/// answered CDRF_NOTIFYSUBITEMDRAW, each of the row's cells (the stage
/// with CDDS_SUBITEM, iSubItem, the cell) likewise; CDRF_NOTIFYPOSTPAINT
/// after each (CDDS_ITEMPOSTPAINT) and the whole (CDDS_POSTPAINT).
/// WinForms' OwnerDraw ListView draws its items there (DrawItem,
/// DrawSubItem), and colours them (ListViewItem.ForeColor, BackColor).
fn paint_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    use crate::win32::{
        gdi::sys_color,
        gfx::Rect,
        header::{dc_font_colour, CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDIS_SELECTED, CDRF_NEWFONT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT},
    };
    let view = view_of(ctx, hwnd);
    if view != LVS_REPORT {
        return paint_icons(ctx, memory, hwnd, view);
    }
    // The column header is a window of its own (#534), over the rows'
    // top; a list without one draws its titles itself.
    ensure_header(ctx, memory, hwnd);
    layout_header(ctx, memory, hwnd);
    let own_titles = header_of(ctx, hwnd) == 0;
    let small_images = with_list(ctx, hwnd, |list| list.images[1]);
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let (width, height) = client_size(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    let rows = visible_rows(ctx, hwnd);
    // Only the rows shown are copied (a virtual list's others do not
    // exist), and the parent gives the texts it keeps itself.
    let (columns_kept, top, mut shown, background) = with_list(ctx, hwnd, |list| {
        let shown: Vec<ListItem> = (list.top..(list.top + rows).min(list.items.len())).filter_map(|i| list.items.get(i)).collect();
        (list.columns.clone(), list.top, shown, list.bk_colour)
    });
    let columns = columns_kept.len().max(1);
    for (offset, item) in shown.iter_mut().enumerate() {
        for sub in 0..columns {
            if item.is_callback(sub) {
                let value = display_text(ctx, memory, hwnd, top + offset, sub);
                if item.texts.len() <= sub {
                    item.texts.resize(sub + 1, Vec::new());
                }
                item.texts[sub] = value;
            }
        }
    }
    let layout = report_layout(ctx, hwnd, &columns_kept);
    // Each row's small image, when the list has a small image list.
    let row_images: Vec<Option<crate::win32::icon::IconImage>> = shown.iter().map(|item| list_image(ctx, small_images, item.image).1).collect();
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let (header, row_height, list_width) = (layout.header, layout.row_height, layout.list_width);
    let client = Rect::new(0, 0, width, height);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            // LVM_SETBKCOLOR's colour (CLR_NONE: none).
            match background {
                Some(CLR_NONE) => {}
                Some(colour) => p.fill(client, custom_colour(colour).unwrap_or(sys_color(5))),
                None => p.fill(client, sys_color(5)),
            }
            // Column headers.
            let mut x = -layout.left;
            if header > 0 && own_titles {
                for &index in &layout.order {
                    let column_width = columns_kept[index].1;
                    let cell = Rect::new(x, 0, (x + column_width).min(list_width), header);
                    p.fill(cell, sys_color(15));
                    p.raised_button(cell);
                    x += column_width;
                }
                if x < list_width {
                    let rest = Rect::new(x, 0, list_width, header);
                    p.fill(rest, sys_color(15));
                    p.raised_button(rest);
                }
            }
        });
    }
    if own_titles {
        draw_texts(ctx, memory, hwnd, hdc, &font, &title_texts(&layout, &font));
    }
    let draw = ListDraw::begin(ctx, memory, hwnd, hdc);
    let show_always = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_SHOWSELALWAYS != 0);
    let (list_colours, full_row) = with_list(ctx, hwnd, |list| ((list.text_colour.unwrap_or(CLR_DEFAULT), list.text_bk_colour.unwrap_or(CLR_DEFAULT)), list.ex_style & LVS_EX_FULLROWSELECT != 0));
    let ask = |memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: (u32, u32, u32), sub: u32| draw.as_ref().map_or(0, |d| d.ask(ctx, memory, stage, rect, item, sub));
    let flags = ask(memory, CDDS_PREPAINT, client, (0, 0, 0), 0);
    if flags & CDRF_SKIPDEFAULT == 0 {
        for (row, item) in shown.iter().enumerate() {
            let index = top + row;
            let label = item.texts.first().map_or(&[][..], |t| t);
            let rects = layout.item(row as i32, font.width(label));
            let state = if item.state & LVIS_SELECTED != 0 { CDIS_SELECTED } else { 0 } | if item.state & LVIS_FOCUSED != 0 && focused { CDIS_FOCUS } else { 0 };
            let mut spec = (index as u32, state, item.lparam);
            let item_flags = match &draw {
                Some(d) if flags & CDRF_NOTIFYITEMDRAW != 0 => {
                    d.reset(memory);
                    dc_font_colour(ctx, hdc, Some((font.handle(), sys_color(8))));
                    let answer = d.ask(ctx, memory, CDDS_ITEMPREPAINT, rects.bounds, spec, 0);
                    // The state as the parent left it: one clearing
                    // CDIS_SELECTED keeps its own colours (#620).
                    spec.1 = d.state(memory);
                    answer
                }
                _ => 0,
            };
            if item_flags & CDRF_SKIPDEFAULT != 0 {
                continue;
            }
            let mut cell_font = if item_flags & CDRF_NEWFONT != 0 { ListFont::of_handle(ctx, dc_font_colour(ctx, hdc, None).0).like(&font) } else { ListFont::of(ctx, hwnd) };
            for &sub in &layout.order {
                let cell = layout.cell(row as i32, sub).unwrap_or(rects.bounds);
                let sub_flags = match &draw {
                    Some(d) if item_flags & CDRF_NOTIFYSUBITEMDRAW != 0 => {
                        let flags = d.ask(ctx, memory, CDDS_ITEMPREPAINT | CDDS_SUBITEM, cell, spec, sub as u32);
                        spec.1 = d.state(memory);
                        if flags & CDRF_NEWFONT != 0 {
                            cell_font = ListFont::of_handle(ctx, dc_font_colour(ctx, hdc, None).0).like(&font);
                        }
                        flags
                    }
                    _ => 0,
                };
                if sub_flags & CDRF_SKIPDEFAULT != 0 {
                    continue;
                }
                // The colours the parent left in the structure (as
                // Windows takes them, CDRF_NEWFONT or not), else the
                // list's.
                let (text, text_bk) = match &draw {
                    Some(d) if flags & CDRF_NOTIFYITEMDRAW != 0 => d.colours(memory),
                    _ => list_colours,
                };
                let (text, text_bk) = (custom_colour(text), custom_colour(text_bk));
                // The first column's cell: the checkbox, the image, the
                // label highlighted when selected (its text; with
                // LVS_EX_FULLROWSELECT the rest of the row too, #620).
                let first = sub == 0;
                let rects = layout.item(row as i32, cell_font.width(label));
                let selected = spec.1 & CDIS_SELECTED != 0;
                let highlight = row_highlight(first, full_row, selected, focused, show_always);
                let label_cell = Rect::new(rects.label.left, cell.top, cell.right, cell.bottom);
                {
                    let mut shared = ctx.shared.borrow_mut();
                    user::with_painter(&mut shared, hwnd, true, |p| {
                        if let Some(colour) = text_bk {
                            p.fill(if first { label_cell } else { cell }, colour);
                        }
                        if let Some(colour) = highlight {
                            p.fill(if !first { cell } else if full_row { label_cell } else { rects.text }, colour);
                        }
                        if !first {
                            return;
                        }
                        let y = rects.bounds.top;
                        if let Some(check) = rects.state {
                            paint_checkbox(p, check, (item.state & LVIS_STATEIMAGEMASK) >> 12 == 2);
                        }
                        if let (Some((_, ih)), Some(Some(image))) = (layout.image, row_images.get(row)) {
                            paint_image(p, rects.icon.left, y + (row_height - ih) / 2, image);
                        }
                    });
                }
                let highlighted = highlight.is_some() && focused;
                if let Some(text) = cell_text(&layout, &cell_font, row as i32, item, sub, highlighted, text) {
                    draw_texts(ctx, memory, hwnd, hdc, &cell_font, &[text]);
                }
                if sub_flags & CDRF_NOTIFYPOSTPAINT != 0 {
                    ask(memory, CDDS_ITEMPOSTPAINT | CDDS_SUBITEM, cell, spec, sub as u32);
                }
            }
            if item_flags & CDRF_NOTIFYPOSTPAINT != 0 {
                ask(memory, CDDS_ITEMPOSTPAINT, rects.bounds, spec, 0);
            }
        }
    }
    if flags & CDRF_NOTIFYPOSTPAINT != 0 {
        ask(memory, CDDS_POSTPAINT, client, (0, 0, 0), 0);
    }
    if let Some(draw) = draw {
        draw.end(ctx);
    }
    paint_marquee(ctx, hwnd);
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

// ── The column header (#534) and label editing (#532) ──────────────────

/// The list's header shows no sort buttons (its titles are not clicked).
const LVS_NOSORTHEADER: u32 = 0x8000;
/// The user may edit an item's label in place.
const LVS_EDITLABELS: u32 = 0x200;
const LVS_EX_HEADERDRAGDROP: u32 = 0x10;
/// The header shown in every view, not only in report view (#627).
const LVS_EX_HEADERINALLVIEWS: u32 = 0x0200_0000;
/// An overflow button on the header when its titles do not fit, in a
/// view other than report view with LVS_EX_HEADERINALLVIEWS (#627).
const LVS_EX_COLUMNOVERFLOW: u32 = 0x8000_0000;
/// A column's drop-down part was clicked (#627): NMLISTVIEW's iSubItem.
const LVN_COLUMNDROPDOWN: u32 = -164i32 as u32;
/// The header's overflow button was clicked (#627): iSubItem the first
/// column not shown whole.
const LVN_COLUMNOVERFLOWCLICK: u32 = -166i32 as u32;
const LVN_COLUMNCLICK: u32 = -108i32 as u32;
const LVN_BEGINLABELEDITA: u32 = -105i32 as u32;
const LVN_BEGINLABELEDITW: u32 = -175i32 as u32;
const LVN_ENDLABELEDITA: u32 = -106i32 as u32;
const LVN_ENDLABELEDITW: u32 = -176i32 as u32;
const LVIF_TEXT: u32 = 0x1;
const LVIF_PARAM: u32 = 0x4;
const LVIF_STATE: u32 = 0x8;
/// The timer of a slow second click on a label (the double-click time:
/// a double click is no edit).
const EDIT_TIMER: u32 = 0x4C45;
const DOUBLE_CLICK_TIME: u32 = 500;
const EN_KILLFOCUS: u32 = 0x0200;
const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_F2: u32 = 0x71;

/// The list's header, if it has one (a window still).
fn header_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    let header = ctx.shared.borrow().gui.ext.find::<Controls>().and_then(|c| c.list_views.get(&hwnd)).map_or(0, |l| l.header);
    if header != 0 && ctx.shared.borrow().gui.window(header).is_some() { header } else { 0 }
}

/// Send the header a message through its window procedure (a program may
/// have subclassed it), or straight to OTW's when it has none.
fn send_header(ctx: &ApiContext, memory: &mut dyn GuestMemory, header: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    if ctx.shared.borrow().gui.wndproc_for(header).is_some() {
        user::send(ctx, memory, header, msg, wparam, lparam)
    } else {
        crate::win32::header::header_proc(ctx, memory, header, msg, wparam, lparam)
    }
}

/// Make the list's header (SysHeader32) if it has none, with its columns:
/// as Windows' list view does in report view, or for its first column.
/// Its buttons are clicked unless LVS_NOSORTHEADER, and a divider dragged
/// resizes as it goes (HDS_FULLDRAG). 0 if it cannot be made.
fn ensure_header(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let existing = header_of(ctx, hwnd);
    if existing != 0 {
        return existing;
    }
    let Some((style, font)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.style, w.font)) else { return 0 };
    use crate::win32::header::{HDS_BUTTONS, HDS_DRAGDROP, HDS_FULLDRAG};
    let buttons = if style & LVS_NOSORTHEADER == 0 { HDS_BUTTONS } else { 0 };
    // LVS_EX_HEADERDRAGDROP: its titles are dragged to reorder (#605).
    let drag = if with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_HEADERDRAGDROP != 0) { HDS_DRAGDROP } else { 0 };
    let params = user::CreateParams { class: "SysHeader32".into(), style: 0x4000_0000 | HDS_FULLDRAG | buttons | drag, parent: hwnd, ..Default::default() };
    let header = user::create_window(ctx, memory, params);
    if header == 0 {
        return 0;
    }
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(header) {
        window.font = font;
    }
    let columns = with_list(ctx, hwnd, |list| {
        list.header = header;
        list.columns.clone()
    });
    crate::win32::header::with_header(ctx, header, |h| {
        for (index, (title, width)) in columns.into_iter().enumerate() {
            h.insert(index, crate::win32::header::HeaderItem { text: title, width, fmt: crate::win32::header::HDF_STRING, image: -1, ..Default::default() }, None);
        }
    });
    layout_header(ctx, memory, hwnd);
    header
}

/// Place the header over the list's columns: at its top, as wide as the
/// list (left of its scroll bar), its font's height; shown in report
/// view without LVS_NOCOLUMNHEADER, else hidden.
fn layout_header(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let header = header_of(ctx, hwnd);
    if header == 0 {
        return;
    }
    let shown = header_shown(ctx, hwnd);
    let report = view_of(ctx, hwnd) == LVS_REPORT;
    // LVS_EX_COLUMNOVERFLOW: the header's overflow button (HDS_OVERFLOW)
    // in the other views (#627); report view scrolls instead.
    let overflow = !report && with_list(ctx, hwnd, |list| list.ex_style & (LVS_EX_COLUMNOVERFLOW | LVS_EX_HEADERINALLVIEWS) == LVS_EX_COLUMNOVERFLOW | LVS_EX_HEADERINALLVIEWS);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(header) {
        let bit = crate::win32::header::HDS_OVERFLOW;
        window.style = if overflow { window.style | bit } else { window.style & !bit };
    }
    let height = crate::win32::header::layout_height(ctx, header);
    // As wide as the client area and what is scrolled out at its left,
    // where it starts (#881: the list's bars are outside its client).
    let (width, _) = client_size(ctx, hwnd);
    let left = if report { with_list(ctx, hwnd, |list| list.left) } else { 0 };
    let now = ctx.shared.borrow().gui.window(header).map(|w| (w.x, w.y, w.width, w.height, w.visible));
    let Some((x, y, w, h, visible)) = now else { return };
    if (x, y, w, h) != (-left, 0, width + left, height) {
        // SWP_NOZORDER | SWP_NOACTIVATE
        user::set_window_pos(ctx, memory, header, 0, -left, 0, width + left, height, 0x4 | 0x10);
    }
    if visible != shown {
        user::show_window(ctx, memory, header, if shown { 8 } else { 0 });
    }
}

/// A header's style changed (WM_STYLECHANGED, #634): when it is a list
/// view's, the list lays it out again (HDS_FILTERBAR makes it higher)
/// and its rows follow.
pub fn header_restyled(ctx: &ApiContext, memory: &mut dyn GuestMemory, header: u32) {
    let parent = ctx.shared.borrow().gui.window(header).map_or(0, |w| w.parent);
    if parent == 0 || header_of(ctx, parent) != header {
        return;
    }
    layout_header(ctx, memory, parent);
    invalidate_control(ctx, parent);
}

/// The columns as the header has them (titles and widths), after it
/// changed: the header is what the user drags and what a program may
/// change itself (HDM_SETITEM).
fn sync_columns(ctx: &ApiContext, hwnd: u32) {
    let header = header_of(ctx, hwnd);
    if header == 0 {
        return;
    }
    let items = crate::win32::header::with_header(ctx, header, |h| h.items.iter().map(|i| (i.text.clone(), i.width)).collect::<Vec<_>>());
    let changed = with_list(ctx, hwnd, |list| list.columns != items && {
        list.columns = items;
        true
    });
    if changed {
        invalidate_control(ctx, hwnd);
    }
}

/// Change column `index` through the header (HDM_SETITEMW, whose
/// HDN_ITEMCHANGING the parent may refuse), then take the header's
/// columns; whether it changed.
fn change_column(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, header: u32, index: usize, change: &crate::win32::header::Change) -> bool {
    let x64 = memory.ptr_size() == 8;
    let block = user::scratch(ctx, change.room(x64));
    if block == 0 {
        return false;
    }
    change.write(memory, block, true);
    let done = send_header(ctx, memory, header, crate::win32::header::HDM_SETITEMW, index as u32, block) != 0;
    user::free_scratch(ctx, block);
    sync_columns(ctx, hwnd);
    done
}

/// LVM_SETCOLUMNWIDTH: `requested` pixels, or measured
/// (LVSCW_AUTOSIZE, LVSCW_AUTOSIZE_USEHEADER), or under 0 the rest of the
/// list; through the header when there is one.
fn set_column_width(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, column: usize, requested: i32) -> bool {
    let full = client_size(ctx, hwnd).0;
    let measured = matches!(requested, LVSCW_AUTOSIZE | LVSCW_AUTOSIZE_USEHEADER).then(|| autosize_width(ctx, memory, hwnd, column, requested)).flatten();
    let Some(width) = with_list(ctx, hwnd, |list| {
        let others: i32 = list.columns.iter().enumerate().filter(|(i, _)| *i != column).map(|(_, c)| c.1).sum();
        list.columns.get(column).map(|_| match measured {
            Some(width) => width,
            None if requested < 0 => (full - others).max(40),
            None => requested,
        })
    }) else {
        return false;
    };
    let header = header_of(ctx, hwnd);
    if header != 0 {
        let change = crate::win32::header::Change { mask: crate::win32::header::HDI_WIDTH, width, ..Default::default() };
        return change_column(ctx, memory, hwnd, header, column, &change);
    }
    with_list(ctx, hwnd, |list| list.columns[column].1 = width);
    invalidate_control(ctx, hwnd);
    true
}

/// A header's notification to the list (WM_NOTIFY from its header): a
/// title clicked is LVN_COLUMNCLICK, then the notification goes on to the
/// list's parent; a column resized is taken from the header; a divider
/// double-clicked autosizes its column; a title dragged only with
/// LVS_EX_HEADERDRAGDROP. Every one goes on to the list's parent (in its
/// character set), whose answer is the list's, as Windows does.
fn header_notification(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, nmhdr: u32) -> u32 {
    use crate::win32::header::{self as hd, NMHEADER, NMH_CODE, NMH_ITEM};
    let view = crate::win32::x64::View::new(memory, &NMHEADER, nmhdr);
    let code = hd::wide_code(view.get32(memory, NMH_CODE));
    let item = view.get32(memory, NMH_ITEM) as i32;
    match code {
        hd::HDN_ITEMCHANGEDW => sync_columns(ctx, hwnd),
        hd::HDN_ITEMCLICKW => {
            notify_list(ctx, memory, hwnd, LVN_COLUMNCLICK, -1, item as u32, 0, 0);
        }
        hd::HDN_DIVIDERDBLCLICKW => {
            if item >= 0 {
                set_column_width(ctx, memory, hwnd, item as usize, LVSCW_AUTOSIZE);
            }
        }
        hd::HDN_BEGINDRAG if with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_HEADERDRAGDROP == 0) => return 1,
        // A column dropped (#605): the header moves it once this returns
        // FALSE; the rows follow its order when they are drawn.
        hd::HDN_ENDDRAG => invalidate_control(ctx, hwnd),
        // The header's custom drawing is the list's own (a program
        // subclassing the list sees it, as WinForms' OwnerDraw
        // DrawColumnHeader does); its parent is not told, as on Windows
        // (#607).
        hd::NM_CUSTOMDRAW => return 0,
        hd::HDN_GETDISPINFOW => return forward_dispinfo(ctx, memory, hwnd, nmhdr),
        // A column's drop-down part (LVCFMT_SPLITBUTTON, the header's
        // HDF_SPLITBUTTON) and the overflow button (#627): the list's own
        // notifications, the column in iSubItem; the header's are not
        // handed on.
        hd::HDN_DROPDOWN => {
            notify_list(ctx, memory, hwnd, LVN_COLUMNDROPDOWN, -1, item as u32, 0, 0);
            return 0;
        }
        hd::HDN_OVERFLOWCLICK => {
            notify_list(ctx, memory, hwnd, LVN_COLUMNOVERFLOWCLICK, -1, item as u32, 0, 0);
            return 0;
        }
        // A key on the header: the list keeps it, as Windows' does (Wine's
        // tests, listview.c test_header_notification2, which pass there);
        // so a tracking start, a double click and a filter's edit (#636).
        hd::HDN_ITEMKEYDOWN | hd::HDN_BEGINTRACKW | hd::HDN_ITEMDBLCLICKW | hd::HDN_BEGINFILTEREDIT | hd::HDN_ENDFILTEREDIT => return 0,
        // The first column's checkbox (LVS_EX_CHECKBOXES, HDF_CHECKBOX):
        // the list ticks or unticks every row and the checkbox itself
        // (#636); the parent is not told of the click.
        hd::HDN_ITEMSTATEICONCLICK => {
            if item == 0 {
                check_all(ctx, memory, hwnd);
            }
            return 0;
        }
        _ => {}
    }
    forward_header(ctx, memory, hwnd, nmhdr, code)
}

/// The header's checkbox over the first column clicked (#636): with
/// LVS_EX_CHECKBOXES every row ticked (or all unticked when it was
/// ticked), the parent told of each (LVN_ITEMCHANGED), and the header's
/// HDF_CHECKED set to match.
fn check_all(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    use crate::win32::header::{self as hd, HDF_CHECKBOX, HDF_CHECKED};
    let header = header_of(ctx, hwnd);
    if header == 0 || with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES == 0) {
        return;
    }
    let Some(fmt) = hd::with_header(ctx, header, |h| h.items.first().map(|i| i.fmt)) else { return };
    if fmt & HDF_CHECKBOX == 0 {
        return;
    }
    let checked = fmt & HDF_CHECKED == 0;
    let state = if checked { 2 << 12 } else { 1 << 12 };
    // A virtual list's rows' checks are its program's (LVS_OWNERDATA).
    if !with_list(ctx, hwnd, |list| list.items.is_virtual()) {
        let count = with_list(ctx, hwnd, |list| list.items.len());
        for index in 0..count {
            set_state(ctx, memory, hwnd, index, state, LVIS_STATEIMAGEMASK);
        }
    }
    let change = hd::Change { mask: hd::HDI_FORMAT, fmt: if checked { fmt | HDF_CHECKED } else { fmt & !HDF_CHECKED }, ..Default::default() };
    change_column(ctx, memory, hwnd, header, 0, &change);
}

/// Hand the header's HDN_GETDISPINFO on to the list's parent (#607): an
/// NMHDDISPINFO in its character set (an ANSI parent fills a buffer of
/// its own), and its answer (mask, text, image) back into the header's.
fn forward_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, nmhdr: u32) -> u32 {
    use crate::win32::header::{NMHDDISPINFO, NMHDI_CCH, NMHDI_IMAGE, NMHDI_MASK, NMHDI_TEXT};
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    if parent == 0 {
        return 0;
    }
    const CAPACITY: u32 = 260;
    let size = NMHDDISPINFO.size(memory.ptr_size() == 8);
    let Some(bytes) = memory.read_bytes(nmhdr, size as usize) else { return 0 };
    let block = user::scratch(ctx, size + CAPACITY);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &bytes);
    let wide = crate::win32::controls::notifies_wide(ctx, parent);
    let (original, copy) = (crate::win32::x64::View::new(memory, &NMHDDISPINFO, nmhdr), crate::win32::x64::View::new(memory, &NMHDDISPINFO, block));
    let (buffer, capacity) = (original.get32(memory, NMHDI_TEXT), original.get32(memory, NMHDI_CCH));
    copy.set(memory, 2, if wide { crate::win32::header::HDN_GETDISPINFOW } else { crate::win32::header::ansi_code(crate::win32::header::HDN_GETDISPINFOW) });
    if !wide {
        let _ = memory.write_bytes(block + size, &[0]);
        copy.set(memory, NMHDI_TEXT, block + size);
        copy.set(memory, NMHDI_CCH, CAPACITY);
    }
    let id = copy.get32(memory, 1);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    for field in [NMHDI_MASK, NMHDI_IMAGE] {
        let value = copy.get32(memory, field);
        original.set(memory, field, value);
    }
    let at = copy.get32(memory, NMHDI_TEXT);
    if wide {
        original.set(memory, NMHDI_TEXT, at);
    } else if at >= 0x10000 && at != u32::MAX && buffer != 0 && capacity > 0 {
        let text = crate::win32::read_cstr(memory, at);
        let count = text.len().min(capacity as usize - 1);
        unicode::write_wide(memory, buffer, &unicode::ansi_to_wide(&text[..count]), true);
    }
    user::free_scratch(ctx, block);
    result
}

/// Hand a header's notification on to the list's parent: the header's
/// NMHDR (and NMHEADER), its code in the parent's character set.
fn forward_header(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, nmhdr: u32, code: u32) -> u32 {
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    if parent == 0 {
        return 0;
    }
    let x64 = memory.ptr_size() == 8;
    // HDN_* (HDN_FIRST -300 down to HDN_LAST -399) carry an NMHEADER.
    let hdn = (-399..=-300).contains(&(code as i32));
    let size = if hdn { crate::win32::header::NMHEADER.size(x64) } else { crate::win32::x64::NMHDR.size(x64) };
    let Some(bytes) = memory.read_bytes(nmhdr, size as usize) else { return 0 };
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &bytes);
    let wide = crate::win32::controls::notifies_wide(ctx, parent);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    view.set(memory, 2, if wide { code } else { crate::win32::header::ansi_code(code) });
    let id = view.get32(memory, 1);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// Send the parent an NMLVDISPINFO of item `index` (LVN_BEGINLABELEDIT,
/// LVN_ENDLABELEDIT): its lParam and state, and `text` (None: a NULL
/// pszText, an edit cancelled or unchanged), in the parent's character
/// set; the parent's answer.
fn notify_label(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, (wide_code, ansi_code): (u32, u32), index: usize, text: Option<&[u16]>) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return 0,
    };
    let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else { return 0 };
    let wide = crate::win32::controls::notifies_wide(ctx, parent);
    let x64 = memory.ptr_size() == 8;
    let header = crate::win32::x64::NMHDR.size(x64);
    let size = header + crate::win32::x64::LVITEM.size(x64);
    let chars = text.map_or(0, |t| t.len() as u32 + 1).max(260);
    let block = user::scratch(ctx, size + 2 * chars);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (size + 2 * chars) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, if wide { wide_code } else { ansi_code }].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let lvitem = block + header;
    let buffer = block + size;
    let (va, capacity) = match text {
        Some(text) => {
            put_text(memory, buffer, chars, text, wide);
            (buffer, chars)
        }
        None => (0, 0),
    };
    for (field, value) in [(0, LVIF_PARAM | LVIF_STATE | LVIF_TEXT), (1, index as u32), (2, 0), (3, item.state), (4, u32::MAX), (5, va), (6, capacity), (8, item.lparam)] {
        set_lvi(memory, lvitem, field, value);
    }
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

fn is_window(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some()
}

/// LVM_EDITLABEL: edit item `index`'s label in place. An edit already
/// open ends first (its text kept, as when it loses the focus). The item
/// is selected and focused, an Edit control made over its label with its
/// text, in the list's font, and the parent told (LVN_BEGINLABELEDIT,
/// LVM_GETEDITCONTROL giving the edit meanwhile); unless it refuses
/// (TRUE), the edit is shown with all its text selected and the focus.
/// The edit, or 0.
fn begin_label_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> u32 {
    end_label_edit(ctx, memory, hwnd, true);
    if !is_window(ctx, hwnd) || index >= with_list(ctx, hwnd, |list| list.items.len()) {
        return 0;
    }
    set_selection(ctx, memory, hwnd, index);
    ensure_visible(ctx, hwnd, index);
    // (An icon view comes to the item as its bars follow it.)
    sync_list_scroll(ctx, memory, hwnd);
    let Some(rects) = item_rects(ctx, memory, hwnd, index) else { return 0 };
    let text = display_text(ctx, memory, hwnd, index, 0);
    let font = ListFont::of(ctx, hwnd);
    let (client_width, _) = client_size(ctx, hwnd);
    let label = rects.label;
    let width = (font.width(&text) + 24).max(label.width()).max(40).min((client_width - label.left).max(40));
    // WS_CHILD | WS_BORDER | ES_AUTOHSCROLL: hidden until the parent
    // agrees.
    let params = user::CreateParams {
        class: "Edit".into(),
        // (The label whole, #717.)
        title: unicode::wide_to_ansi(&text),
        title_wide: Some(text.clone()),
        style: 0x4000_0000 | 0x0080_0000 | 0x80,
        x: label.left,
        y: label.top - 1,
        width,
        height: label.height() + 2,
        parent: hwnd,
        ..Default::default()
    };
    let edit = user::create_window(ctx, memory, params);
    if edit == 0 {
        return 0;
    }
    let proc_va = ctx.builtin_proc("OTW_LabelEditProc");
    let list_font = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(edit) {
        if proc_va != 0 {
            window.wndproc = proc_va;
        }
        window.font = list_font;
    }
    with_list(ctx, hwnd, |list| list.edit = Some(LabelEdit { hwnd: edit, item: index, ending: false }));
    if notify_label(ctx, memory, hwnd, (LVN_BEGINLABELEDITW, LVN_BEGINLABELEDITA), index, Some(&text)) != 0 {
        if is_window(ctx, hwnd) {
            with_list(ctx, hwnd, |list| list.edit = None);
        }
        user::destroy_window(ctx, memory, edit);
        return 0;
    }
    if !is_window(ctx, hwnd) || !is_window(ctx, edit) {
        return 0;
    }
    user::show_window(ctx, memory, edit, 5);
    user::set_focus(ctx, memory, edit);
    user::send(ctx, memory, edit, 0x00B1, 0, u32::MAX); // EM_SETSEL: all of it
    edit
}

/// End the label being edited: the parent is told (LVN_ENDLABELEDIT)
/// with the edit's text when `save` and it differs from the item's, else
/// with none (Escape, LVM_CANCELEDITLABEL, the same text); the item takes
/// the text when the parent answers TRUE. Then the edit goes, the focus
/// back to the list if the edit had it. Whether the parent took it.
fn end_label_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, save: bool) -> bool {
    if !is_window(ctx, hwnd) {
        return false;
    }
    let edit = with_list(ctx, hwnd, |list| match &mut list.edit {
        Some(edit) if !edit.ending => {
            edit.ending = true;
            Some(*edit)
        }
        _ => None,
    });
    let Some(edit) = edit else { return false };
    let typed = save.then(|| ctx.shared.borrow().gui.window(edit.hwnd).map(crate::win32::controls::edit_units)).flatten();
    let current = display_text(ctx, memory, hwnd, edit.item, 0);
    let changed = typed.filter(|text| *text != current);
    let taken = notify_label(ctx, memory, hwnd, (LVN_ENDLABELEDITW, LVN_ENDLABELEDITA), edit.item, changed.as_deref()) != 0;
    if !is_window(ctx, hwnd) {
        return false;
    }
    if taken {
        if let Some(text) = changed {
            // A virtual list's labels, and those the parent gives, are the
            // parent's to keep.
            let set = with_list(ctx, hwnd, |list| list.items.kept_mut(edit.item).filter(|item| !item.is_callback(0)).map(|item| item.set_text(0, Some(text))));
            if set.is_some() {
                resort_label(ctx, hwnd, edit.item);
            }
        }
    }
    with_list(ctx, hwnd, |list| list.edit = None);
    if ctx.shared.borrow().gui.focus_hwnd == edit.hwnd {
        user::set_focus(ctx, memory, hwnd);
    }
    if is_window(ctx, edit.hwnd) {
        user::destroy_window(ctx, memory, edit.hwnd);
    }
    invalidate_control(ctx, hwnd);
    taken
}

/// Start or stop the slow-click timer.
fn edit_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, on: bool) {
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.timers.retain(|t| !(t.hwnd == hwnd && t.id == u64::from(EDIT_TIMER)));
    if on {
        let due = shared.ticks() + u64::from(DOUBLE_CLICK_TIME);
        shared.gui.timers.push(crate::win32::GuestTimer { hwnd, thread, id: u64::from(EDIT_TIMER), interval: DOUBLE_CLICK_TIME, proc_va: 0, due });
    }
}

/// The Edit control of a label being edited (comctl32 subclasses it so):
/// Enter ends the edit keeping its text, Escape without; it wants every
/// key, so a dialog's IsDialogMessage leaves Enter and Escape to it.
/// Losing the focus ends it too (EN_KILLFOCUS, to the list).
pub fn label_edit_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        // WM_GETDLGCODE: DLGC_WANTARROWS | DLGC_WANTALLKEYS
        0x0087 => 0x1 | 0x4,
        0x0100 if wparam == VK_RETURN || wparam == VK_ESCAPE => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            // A header's filter typed in place (#608), or a label.
            if crate::win32::header::is_header(ctx, parent) {
                crate::win32::header::end_filter_edit(ctx, memory, parent, wparam == VK_RETURN);
            } else if crate::win32::datetime::is_date_picker(ctx, parent) {
                // A date picker's typed date (DTS_APPCANPARSE, #626).
                crate::win32::datetime::end_user_string(ctx, memory, parent, wparam == VK_RETURN);
            } else {
                end_label_edit(ctx, memory, parent, wparam == VK_RETURN);
            }
            0
        }
        // WM_CHAR of Enter and Escape: nothing to type.
        0x0102 if wparam == VK_RETURN || wparam == VK_ESCAPE => 0,
        _ => crate::win32::controls::control_proc(ctx, memory, "OTW_EditProc", hwnd, msg, wparam, lparam),
    }
}

/// LVM_CREATEDRAGIMAGE.
const LVM_CREATEDRAGIMAGE: u32 = 0x1021;
/// The registered message the source helper sends a window for its drag
/// image (DI_GETDRAGIMAGE).
const DI_GETDRAGIMAGE: &str = "ShellGetDragImage";
/// How opaque the image of dragged items is: translucent, as Windows
/// shows a list view's.
const DRAG_ALPHA: u32 = 0xC0;

/// What of item `index` a drag image shows, in the list's client
/// coordinates: its image and its label's text, as the list shows them.
fn drag_parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Vec<crate::win32::gfx::Rect> {
    let Some(rects) = item_rects(ctx, memory, hwnd, index) else { return Vec::new() };
    let (width, height) = client_size(ctx, hwnd);
    let client = crate::win32::gfx::Rect::new(0, 0, width, height);
    [rects.icon, rects.text].into_iter().map(|r| r.intersect(&client)).filter(|r| !r.is_empty()).collect()
}

/// The pixels of `parts` (client coordinates) as the list shows them,
/// each `alpha` opaque and the rest see-through: the box they are in,
/// and its pixels (0xAARRGGBB, straight alpha), read by `at`.
fn drag_pixels(parts: &[crate::win32::gfx::Rect], alpha: u32, at: impl Fn(i32, i32) -> Option<u32>) -> Option<(crate::win32::gfx::Rect, Vec<u32>)> {
    let first = *parts.first()?;
    let bounds = parts.iter().fold(first, |b, r| b.union(r));
    let (w, h) = (bounds.width(), bounds.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut pixels = vec![0u32; (w * h) as usize];
    for part in parts {
        for y in part.top..part.bottom {
            for x in part.left..part.right {
                if let Some(colour) = at(x, y) {
                    pixels[((y - bounds.top) * w + x - bounds.left) as usize] = alpha << 24 | colour & 0xFF_FFFF;
                }
            }
        }
    }
    Some((bounds, pixels))
}

/// The list's pixels at (x, y) of its client area, as it last drew
/// them (its pending paint done first).
fn drawn_pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, parts: &[crate::win32::gfx::Rect], alpha: u32) -> Option<(crate::win32::gfx::Rect, Vec<u32>)> {
    user::update_window(ctx, memory, hwnd);
    let shared = ctx.shared.borrow();
    let (top, ox, oy, _) = user::dc_geometry(&shared.gui, hwnd, true)?;
    let surface = shared.gdi.surfaces.get(&top)?;
    drag_pixels(parts, alpha, |x, y| surface.get(x + ox, y + oy))
}

/// DI_GETDRAGIMAGE: the SHDRAGIMAGE at `info` (size, offset of the
/// pointer in it, a 32-bit bitmap with alpha, colour key) filled with the
/// image of the selected items, the pointer where it is over them.
/// Nonzero when it was.
// ── The marquee (#764) ──────────────────────────────────────────────

/// How often a marquee held past the list's edge scrolls.
const MARQUEE_TICK_US: u64 = 50_000;

/// A client point in the list's content: the report view's counted from
/// its first row's top (its rows scroll), the icon views' as they are.
fn to_content(ctx: &ApiContext, hwnd: u32, (x, y): (i32, i32)) -> (i32, i32) {
    if view_of(ctx, hwnd) != LVS_REPORT {
        return (x, y);
    }
    let top = with_list(ctx, hwnd, |list| list.top) as i32;
    (x, y - header_height(ctx, hwnd) + top * row_height(ctx, hwnd))
}

/// A content rectangle on the client (where the marquee is drawn).
fn to_client(ctx: &ApiContext, hwnd: u32, (left, top, right, bottom): (i32, i32, i32, i32)) -> crate::win32::gfx::Rect {
    let (_, y) = to_content(ctx, hwnd, (0, 0));
    crate::win32::gfx::Rect::new(left, top - y, right, bottom - y)
}

/// The items a marquee's frame (content coordinates) touches, in order,
/// as Wine's iterator_frameditems_absolute: the report view's rows it
/// spans left of the columns' end; the icon views' items whose cells it
/// overlaps.
fn marquee_items(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, frame: (i32, i32, i32, i32)) -> Vec<usize> {
    use crate::win32::listselect::{overlaps, report_rows_in};
    let view = view_of(ctx, hwnd);
    if view == LVS_REPORT {
        let (columns, count) = with_list(ctx, hwnd, |list| (list.columns.iter().map(|c| c.1).collect::<Vec<i32>>(), list.items.len()));
        let width = if columns.is_empty() { client_size(ctx, hwnd).0 } else { columns.iter().sum() };
        return report_rows_in(frame, row_height(ctx, hwnd), count, width).collect();
    }
    let font = ListFont::of(ctx, hwnd);
    let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    (0..widths.len()).filter(|&i| {
        let cell = layout.cell_of(i);
        overlaps((cell.left, cell.top, cell.right, cell.bottom), frame)
    }).collect()
}

/// A marquee dragged from client point `at` (pressed on no item), as
/// Windows' list follows it until the button is let go (Wine's
/// LISTVIEW_MouseMove, LISTVIEW_MarqueeHighlight, LISTVIEW_ScrollTimer):
/// the items its frame touches are selected (with Ctrl, toggled), those
/// it leaves go back; held past the report view's rows it scrolls. The
/// frame is drawn dotted while it lasts.
fn marquee(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, at: (i32, i32)) {
    use crate::win32::listselect::{frame, marquee_changes, marquee_scroll};
    let origin = to_content(ctx, hwnd, at);
    let mut inside: Vec<usize> = Vec::new();
    let client_point = |ctx: &ApiContext, (x, y): (i32, i32)| {
        let shared = ctx.shared.borrow();
        let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
        (x - cx, y - cy)
    };
    let mut point = client_point(ctx, ctx.shared.borrow().gui.cursor);
    let update = |ctx: &ApiContext, memory: &mut dyn GuestMemory, point: (i32, i32), inside: &mut Vec<usize>| {
        let (width, height) = client_size(ctx, hwnd);
        let clamped = (point.0.clamp(0, width), point.1.clamp(header_height(ctx, hwnd), height));
        let frame = frame(origin, to_content(ctx, hwnd, clamped));
        let new = marquee_items(ctx, memory, hwnd, frame);
        let ctrl = ctx.shared.borrow().gui.keys[0x11] & 0x80 != 0;
        let changes = with_list(ctx, hwnd, |list| marquee_changes(inside, &new, ctrl, |i| list.items.state(i).unwrap_or(0) & LVIS_SELECTED != 0));
        let wanted: Vec<_> = changes.into_iter().map(|(i, select)| (i, if select { LVIS_SELECTED } else { 0 }, LVIS_SELECTED)).collect();
        set_states(ctx, memory, hwnd, &wanted);
        *inside = new;
        let drawn = to_client(ctx, hwnd, frame);
        with_list(ctx, hwnd, |list| list.marquee = Some(drawn));
        invalidate_control(ctx, hwnd);
    };
    update(ctx, memory, point, &mut inside);
    loop {
        match user::next_held(ctx, memory, MARQUEE_TICK_US) {
            user::Held::Move(x, y) => {
                point = client_point(ctx, (x, y));
                update(ctx, memory, point, &mut inside);
            }
            user::Held::Tick if view_of(ctx, hwnd) == LVS_REPORT => {
                let (shown, (_, height), header, row) = (visible_rows(ctx, hwnd), client_size(ctx, hwnd), header_height(ctx, hwnd), row_height(ctx, hwnd));
                let scrolled = with_list(ctx, hwnd, |list| {
                    let top = marquee_scroll(list.top, shown, list.items.len(), point.1, (header, height), row);
                    core::mem::replace(&mut list.top, top) != top
                });
                if scrolled {
                    update(ctx, memory, point, &mut inside);
                }
            }
            user::Held::Tick => {}
            user::Held::Released => break,
        }
        if !is_window(ctx, hwnd) {
            return;
        }
    }
    with_list(ctx, hwnd, |list| list.marquee = None);
    invalidate_control(ctx, hwnd);
}

/// Draw the marquee's frame, dotted, over the items.
fn paint_marquee(ctx: &ApiContext, hwnd: u32) {
    let Some(rect) = with_list(ctx, hwnd, |list| list.marquee) else { return };
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        let colour = 0x000000;
        for x in rect.left..=rect.right {
            if (x + rect.top) % 2 == 0 {
                p.pixel(x, rect.top, colour);
                p.pixel(x, rect.bottom, colour);
            }
        }
        for y in rect.top..=rect.bottom {
            if (rect.left + y) % 2 == 0 {
                p.pixel(rect.left, y, colour);
                p.pixel(rect.right, y, colour);
            }
        }
    });
}

/// The most items a drag image shows.
const DRAG_IMAGE_ITEMS: usize = 64;

fn shell_drag_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, info: u32) -> u32 {
    if info == 0 {
        return 0;
    }
    // (A virtual list's first rows of all those selected.)
    let selected: Vec<usize> = with_list(ctx, hwnd, |list| list.items.selected(DRAG_IMAGE_ITEMS));
    let parts: Vec<_> = selected.into_iter().flat_map(|index| drag_parts(ctx, memory, hwnd, index)).collect();
    let Some((bounds, pixels)) = drawn_pixels(ctx, memory, hwnd, &parts, DRAG_ALPHA) else { return 0 };
    // Where the pointer is in the image.
    let (cx, cy) = ctx.shared.borrow().gui.cursor;
    let (sx, sy) = user::client_screen_origin(&ctx.shared.borrow().gui, hwnd);
    let offset = ((cx - sx - bounds.left).clamp(0, bounds.width() - 1), (cy - sy - bounds.top).clamp(0, bounds.height() - 1));
    let premultiplied = pixels.iter().map(|&p| premultiply(p)).collect();
    let surface = crate::win32::gfx::Surface { width: bounds.width(), height: bounds.height(), bits_per_pixel: 32, pixels: premultiplied, alpha: true, drawn: None };
    let bitmap = crate::win32::gdi::insert_bitmap(ctx, surface);
    let size = memory.ptr_size();
    for (at, value) in [(0, bounds.width()), (4, bounds.height()), (8, offset.0), (12, offset.1)] {
        let _ = memory.write_u32(info + at, value as u32);
    }
    let _ = memory.write_ptr(info + 16, u64::from(bitmap));
    let _ = memory.write_u32(info + 16 + size, 0xFFFF_FFFF);
    1
}

/// 0xAARRGGBB with straight alpha, premultiplied (a DIB's for AlphaBlend).
fn premultiply(p: u32) -> u32 {
    let a = p >> 24;
    let ch = |shift: u32| ((p >> shift & 0xFF) * a / 255) << shift;
    a << 24 | ch(16) | ch(8) | ch(0)
}

/// LVM_CREATEDRAGIMAGE: an image list with item `index`'s image and
/// label as the list draws them (see-through around them), and its upper
/// left, in the list's client coordinates, at `at` (a POINT).
fn create_drag_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, at: u32) -> u32 {
    let parts = drag_parts(ctx, memory, hwnd, index);
    let Some((bounds, pixels)) = drawn_pixels(ctx, memory, hwnd, &parts, 0xFF) else { return 0 };
    let image = crate::win32::icon::IconImage { width: bounds.width(), height: bounds.height(), pixels: pixels.iter().map(|&p| (p >> 24 != 0).then_some(p & 0xFF_FFFF)).collect() };
    let mut list = crate::win32::commctrl::ImageList::new(bounds.width(), bounds.height(), 0x21, 1, 1);
    list.push(vec![image]);
    if at != 0 {
        let _ = memory.write_u32(at, bounds.left as u32);
        let _ = memory.write_u32(at + 4, bounds.top as u32);
    }
    crate::win32::commctrl::add_image_list(ctx, list)
}

/// The SysListView32 window procedure (report view).
pub fn listview_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let result = listview_proc_inner(ctx, memory, hwnd, msg, wparam, lparam);
    // What may change the rows, the columns, the room or the place
    // scrolled to: the scroll bars follow at once (#881), as a tree
    // view's do (#759). Not WM_DESTROY and after, nor the paint.
    let changes = matches!(msg, 0x0001 | 0x0005 | 0x0030 | 0x007D | 0x0114 | 0x0115 | 0x020A | 0x0100 | 0x004E | 0x000B | 0x0113 | 0x0201 | 0x0203)
        || (0x1000..0x1100).contains(&msg) && !matches!(msg, 0x1004 | 0x1005 | 0x100E | 0x1027 | 0x1028 | 0x1029 | 0x1032 | 0x102C | 0x104B | 0x1073 | 0x1038 | 0x1039);
    if changes && user::is_window(ctx, hwnd) && ctx.shared.borrow().gui.ext.find::<Controls>().is_some_and(|c| c.list_views.contains_key(&hwnd)) {
        widths_after(ctx, hwnd, msg, result);
        sync_list_scroll(ctx, memory, hwnd);
    }
    result
}

/// A list view's scroll bars are its window's own (#881, #898: Windows
/// Server 2022 and 2025, windows-oracle runs 50393678413 and 50468784227,
/// core's testdata/frame883-windows.txt and wrap897-windows.txt), each
/// set and cleared as the items, the columns and the room change (one may
/// bring the other: it takes 17 pixels of the room), whatever the style
/// it was made with said; none with LVS_NOSCROLL.
///
/// * Report view: WS_VSCROLL while its rows do not fit under the header,
///   counting rows (0 to the count less one, a page the rows that fit
///   whole, the position the top row); WS_HSCROLL while its columns are
///   wider than its client area, counting pixels (0 to the columns' width
///   less one, a page the client's width).
/// * List view: WS_HSCROLL while it has more columns than fit whole,
///   counting columns (a page the columns that fit whole); no vertical
///   bar.
/// * Large and small icons: WS_VSCROLL while the items end below the
///   client area, counting pixels (0 to the last item's bottom and one
///   more, a page the client's height), and WS_HSCROLL while they end
///   right of it (#927: the last of a row may, being laid out without
///   the vertical bar; with LVS_ALIGNLEFT they go on in columns).
///
/// The bars follow the list by what it moved, not to where it is: after
/// a program's own SetScrollInfo the bar says the program's position
/// and the list has not moved, and the next line down moves both by one
/// from where each was. Large and small icons go where that leaves them,
/// out of their items too (#927); a report and a list view stay inside
/// theirs.
fn sync_list_scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some((style, width, height)) = ctx.shared.borrow().gui.window(hwnd).map(|w| {
        // The room without either bar.
        let (l, t, r, b) = user::nc_insets_for(w.style & !(user::WS_VSCROLL | user::WS_HSCROLL), w.ex_style, false);
        (w.style, w.width - l - r, w.height - t - b)
    }) else {
        return;
    };
    note_view(ctx, hwnd);
    let view = view_of(ctx, hwnd);
    let bar = user::SCROLL_SIZE;
    let scrolls = style & LVS_NOSCROLL == 0;
    let total = with_list(ctx, hwnd, |list| list.items.len());
    // Each bar's last value and page, and where the list is: down, across
    // (`raw` before it is kept inside its items).
    let (down, across, place, raw);
    let mut icons = false;
    if view == LVS_REPORT {
        let (total, columns) = (total as i32, with_list(ctx, hwnd, |list| list.columns.iter().map(|c| c.1).sum::<i32>()));
        let (header, row) = (header_height(ctx, hwnd), row_height(ctx, hwnd).max(1));
        let fit = |height: i32| ((height - header) / row).max(0);
        let (vertical, horizontal) = if scrolls {
            let mut horizontal = columns > width;
            let vertical = total > fit(height - if horizontal { bar } else { 0 });
            if vertical && !horizontal {
                horizontal = columns > width - bar;
            }
            (total > fit(height - if horizontal { bar } else { 0 }), horizontal)
        } else {
            (false, false)
        };
        user::show_scroll_bar(ctx, memory, hwnd, 1, vertical);
        user::show_scroll_bar(ctx, memory, hwnd, 0, horizontal);
        let client = width - if vertical { bar } else { 0 };
        let rows = fit(height - if horizontal { bar } else { 0 });
        (raw, place) = with_list(ctx, hwnd, |list| {
            let raw = (list.top.min(i32::MAX as usize) as i32, list.left);
            list.top = list.top.min((total - rows.max(1)).max(0) as usize);
            list.left = list.left.clamp(0, (columns - client).max(0));
            (raw, (list.top as i32, list.left))
        });
        down = ((total - 1).max(0), rows.min(total).max(1) as u32);
        across = ((columns - 1).max(0), columns.min(client).max(0) as u32);
    } else if view == LVS_LIST {
        let font = ListFont::of(ctx, hwnd);
        let widest = [icon_widest(ctx, hwnd, view, &font)];
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widest);
        let columns = layout.columns(total);
        let page = (width / layout.cell.0.max(1)).max(0);
        user::show_scroll_bar(ctx, memory, hwnd, 1, false);
        user::show_scroll_bar(ctx, memory, hwnd, 0, scrolls && columns > page.max(1));
        let last = (columns - page.max(1)).max(0);
        down = (0, 0);
        across = ((columns - 1).max(0), page as u32);
        // The item to bring into view, by the least that shows its
        // column whole (as the bars now leave the client area).
        let reveal = with_list(ctx, hwnd, |list| list.reveal.take()).filter(|&index| index < total);
        let wanted = reveal.map(|index| index as i32 / IconLayout::of(ctx, hwnd, view, &font, &widest).per_line);
        let (was, scrolled) = with_list(ctx, hwnd, |list| {
            if let Some(column) = wanted {
                if column < list.scrolled {
                    list.scrolled = column;
                } else if column + 1 > list.scrolled + page.max(1) {
                    list.scrolled = column + 1 - page.max(1);
                }
            }
            let was = list.scrolled;
            list.scrolled = list.scrolled.clamp(0, last);
            (was, list.scrolled)
        });
        (raw, place) = ((0, was), (0, scrolled));
    } else {
        icons = true;
        // (Where the items added would go, for the bars; they take
        // those places when next asked for, in the image lists and
        // room they have then: `settle_icons`.)
        let (unplaced, free_slot) = with_list(ctx, hwnd, |list| (list.items.kept.iter().enumerate().filter(|(_, item)| item.place.is_none()).map(|(index, _)| index).collect::<Vec<_>>(), list.free_slot));
        place_icons(ctx, hwnd);
        let font = ListFont::of(ctx, hwnd);
        let widths = icon_widths(ctx, hwnd, &font);
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
        with_list(ctx, hwnd, |list| {
            list.free_slot = free_slot;
            for index in unplaced {
                if let Some(item) = list.items.kept.get_mut(index) {
                    item.place = None;
                }
            }
        });
        let room = (height - layout.top).max(0);
        // The view rectangle (#989; Windows, lv977.c and lv989.c, runs
        // 50496805347 and 50504499585): the items' bounds and the origin,
        // taken again when the items, the room or the view change, not
        // when the view scrolls. Its bars count from its left and top: an
        // item at -20,300 among large icons of 75 makes it 170 wide from
        // -28, SB_HORZ 0..169 page 169.
        let extent = layout.extent(&widths);
        let key = (extent, (width, height), view | style & LVS_NOSCROLL);
        let origin = with_list(ctx, hwnd, |list| (list.scrolled_across, list.scrolled));
        // (After LVA_SNAPTOGRID the view rectangle is the one before it:
        // Windows' bars stay as they were, though items go past them.)
        let kept = with_list(ctx, hwnd, |list| match core::mem::take(&mut list.snapped) {
            true => list.view_rect.map(|kept| (kept.0, key, kept.2)),
            false => list.view_rect.filter(|kept| kept.1 == key),
        });
        let rect = kept.map_or_else(|| extent.map_or((origin.0, origin.1, origin.0, origin.1), |e| (e.0.min(origin.0), e.1.min(origin.1), e.2, e.3)), |kept| kept.0);
        let size = (rect.2 - rect.0, rect.3 - rect.1);
        // Each bar's way: shown while the view is wider (higher) than the
        // client area, or as wide and reaching past it; not shown but
        // given the view's range, whole in its page, where the view fits
        // but reaches past the client area (Windows: an item at 3,4 makes
        // 0..146 page 147 and moves the origin to -5, the view's left);
        // else left as it is (`hidden`). One bar takes 17 pixels of the
        // room from the other (#927; Windows: 12 large icons in rows of 3
        // cells of 43 end at 131 and 154 in a client area 146 x 96: the
        // vertical bar leaves 129, so the horizontal one comes too: SB_HORZ
        // 0..130 page 129, SB_VERT 0..153 page 79; lv977.c: a view 146
        // wide from -18 in a client area 146 wide from 0 brings both).
        // Taken with the view rectangle, not again as the view scrolls.
        let ways = kept.map_or_else(
            || {
                let reaches = |start: i32, end: i32, at: i32, room: i32| start < at || end > at + room;
                let needs = |extent: i32, start: i32, end: i32, at: i32, room: i32| extent > room || extent == room && reaches(start, end, at, room);
                let (mut vertical, mut horizontal) = (false, false);
                if scrolls {
                    vertical = needs(size.1, rect.1, rect.3, origin.1, room);
                    horizontal = needs(size.0, rect.0, rect.2, origin.0, width - if vertical { bar } else { 0 });
                    if horizontal && !vertical {
                        vertical = needs(size.1, rect.1, rect.3, origin.1, room - bar);
                    }
                }
                let page = ((room - if horizontal { bar } else { 0 }).max(0), (width - if vertical { bar } else { 0 }).max(0));
                let way = |shown: bool, start: i32, end: i32, at: i32, page: i32| match () {
                    _ if shown => IconBar::Shown,
                    _ if scrolls && reaches(start, end, at, page) => IconBar::Set,
                    _ => IconBar::Hidden,
                };
                [way(horizontal, rect.0, rect.2, origin.0, page.1), way(vertical, rect.1, rect.3, origin.1, page.0)]
            },
            |kept| kept.2,
        );
        let (horizontal, vertical) = (ways[0] == IconBar::Shown, ways[1] == IconBar::Shown);
        user::show_scroll_bar(ctx, memory, hwnd, 0, horizontal);
        user::show_scroll_bar(ctx, memory, hwnd, 1, vertical);
        let page = ((room - if horizontal { bar } else { 0 }).max(0), (width - if vertical { bar } else { 0 }).max(0));
        let derive = kept.is_none();
        // A bar not shown (#978; Windows, lvicon927.c, run 50481418143):
        // one that never was keeps the range a window's bar has before it
        // is set, 0..100 with no page, once the other bar was shown or
        // set, and scrolls the view by it (WM_HSCROLL SB_RIGHT goes 100
        // across); one that was shown is 0..0 with a page of 1; one that
        // was set keeps what it was set to (Windows' small icons after
        // LVM_ARRANGE: SB_HORZ 0..158 page 159 as an item at -20 left it).
        // Both bars shown and both going leaves the window none at all
        // (Windows: GetScrollInfo then fails on either, 0..0 page 0, and
        // a bar shown later is as if neither ever was), where one going
        // while the other stays or was never shown is 0..0 page 1.
        let wiped = style & (user::WS_HSCROLL | user::WS_VSCROLL) == user::WS_HSCROLL | user::WS_VSCROLL && ways == [IconBar::Hidden; 2];
        let (shown, set) = with_list(ctx, hwnd, |list| {
            if wiped {
                list.bars_shown = [false; 2];
                list.bars_set = [None; 2];
            }
            list.bars_shown[0] |= horizontal;
            list.bars_shown[1] |= vertical;
            for (index, extent) in [(0, size.0), (1, size.1)] {
                if ways[index] == IconBar::Set {
                    list.bars_set[index] = Some(((extent - 1).max(0), extent.max(0) as u32));
                }
            }
            list.view_rect = Some((rect, key, ways));
            (list.bars_shown, list.bars_set)
        });
        let hidden = |index: usize| match (shown[index], set[index]) {
            (true, _) => (0, 1),
            (false, Some(range)) => range,
            _ if shown[1 - index] || set[1 - index].is_some() => (100, 0),
            _ => (0, 0),
        };
        down = if vertical || !scrolls { ((size.1 - 1).max(0), page.0 as u32) } else if ways[1] == IconBar::Set { ((size.1 - 1).max(0), size.1.max(0) as u32) } else { hidden(1) };
        across = if horizontal {
            ((size.0 - 1).max(0), page.1 as u32)
        } else if !scrolls {
            (0, 0)
        } else if ways[0] == IconBar::Set {
            ((size.0 - 1).max(0), size.0.max(0) as u32)
        } else {
            hidden(0)
        };
        // The item to bring into view, by the least that shows it whole
        // (Windows: LVM_ENSUREVISIBLE of the last of 30 large icons puts
        // its bottom on the client's; of one above, its top on the top).
        let reveal = with_list(ctx, hwnd, |list| list.reveal.take()).filter(|&index| index < widths.len());
        let wanted = reveal.map(|index| layout.content_item(index, widths[index]).bounds);
        raw = with_list(ctx, hwnd, |list| {
            if let Some(item) = wanted {
                for (at, start, end, page) in [(&mut list.scrolled, item.top, item.bottom, page.0.max(1)), (&mut list.scrolled_across, item.left, item.right, page.1.max(1))] {
                    if start < *at {
                        *at = start;
                    } else if end > *at + page {
                        *at = end - page;
                    }
                }
            }
            (list.scrolled, list.scrolled_across)
        });
        place = raw;
        // A view rectangle taken again puts each bar where the origin is
        // in it, and the origin where the bar can go (Windows: the origin
        // at -5 with the view from -28 and a bar of 0..169 page 169 goes
        // to the bar's last position, 1, and the origin to -27).
        if derive && scrolls {
            let rect_at = (rect.1, rect.0);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                for (index, at) in [(1, raw.0 - rect_at.0), (0, raw.1 - rect_at.1)] {
                    w.scroll[index].2 = at;
                }
            }
            with_list(ctx, hwnd, |list| {
                list.synced = place;
                list.asked = (0, 0);
            });
        }
    }
    // What the list moved by since the bars were last brought up to
    // date, and what its bars' arrows, tracks and thumbs asked for (all
    // of it, where the list had less to go: Windows' SB_LEFT of a bar a
    // program put at 4 over a list at its first column leaves the bar at
    // 0).
    let (before, asked) = with_list(ctx, hwnd, |list| (core::mem::replace(&mut list.synced, place), core::mem::take(&mut list.asked)));
    if scrolls {
        // What each bar could not go of what the list moved (down,
        // across).
        let mut short = (0, 0);
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            for (index, (last, page), moved) in [(1, down, raw.0 - before.0 + asked.0), (0, across, raw.1 - before.1 + asked.1)] {
                let wanted = w.scroll[index].2.saturating_add(moved);
                let pos = user::scroll_position(0, last, page, wanted);
                w.scroll[index] = (0, last, pos, page);
                *(if index == 1 { &mut short.0 } else { &mut short.1 }) = wanted - pos;
            }
        }
        // Large and small icons are not kept inside their items (#927):
        // they go as far as their bar does, from where they are. After a
        // program's own SetScrollInfo to 50, the thumb dragged to the
        // top leaves the view 50 above its items (Windows:
        // LVM_GETORIGIN 2,-50).
        if icons && short != (0, 0) {
            with_list(ctx, hwnd, |list| {
                list.scrolled -= short.0;
                list.scrolled_across -= short.1;
                list.synced = (list.scrolled, list.scrolled_across);
            });
        }
    }
    layout_header(ctx, memory, hwnd);
}

/// The widths of an icon view's labels in its font, kept while no label,
/// image list or font changes (`widths_after`), so that a list filled
/// item by item measures each label once. The labels its parent keeps
/// (LPSTR_TEXTCALLBACK) are not asked for here: they count as empty.
fn icon_widths(ctx: &ApiContext, hwnd: u32, font: &ListFont) -> Vec<i32> {
    if let Some(widths) = with_list(ctx, hwnd, |list| list.widths.as_ref().filter(|kept| kept.0 == font.handle && kept.1.len() == list.items.len()).map(|kept| kept.1.clone())) {
        return widths;
    }
    let labels: Vec<Option<Vec<u16>>> = with_list(ctx, hwnd, |list| list.items.labels().map(|label| label.map(<[u16]>::to_vec)).collect());
    let widths: Vec<i32> = labels.iter().map(|label| label.as_ref().map_or(0, |label| font.line_width(label))).collect();
    with_list(ctx, hwnd, |list| list.widths = Some((font.handle, widths.clone())));
    widths
}

/// The widest label a small-icon or list view keeps (its cells' width;
/// large icons' cells are the icon spacing), in its font.
fn icon_widest(ctx: &ApiContext, hwnd: u32, view: u32, font: &ListFont) -> i32 {
    if view == LVS_ICON {
        return 0;
    }
    icon_widths(ctx, hwnd, font).into_iter().max().unwrap_or(0)
}

/// The labels' widths kept (`icon_widths`) after message `msg`, which
/// gave `result`: an item put in is measured alone; what may change the
/// other labels, their order or their size forgets them.
fn widths_after(ctx: &ApiContext, hwnd: u32, msg: u32, result: u32) {
    match msg {
        // LVM_INSERTITEMA/W
        0x1007 | 0x104D if result != u32::MAX => {
            let Some(handle) = with_list(ctx, hwnd, |list| list.widths.as_ref().map(|kept| kept.0)) else { return };
            let font = ListFont::of(ctx, hwnd);
            let label = with_list(ctx, hwnd, |list| list.items.labels().nth(result as usize).flatten().map(<[u16]>::to_vec));
            let width = label.as_ref().map_or(0, |label| font.line_width(label));
            with_list(ctx, hwnd, |list| match &mut list.widths {
                Some((_, widths)) if font.handle == handle && result as usize <= widths.len() => widths.insert(result as usize, width),
                kept => *kept = None,
            });
            let Some(handle) = with_list(ctx, hwnd, |list| list.boxes.as_ref().map(|kept| kept.0)) else { return };
            let measured = label_box(ctx, hwnd, &font, &label.unwrap_or_default(), width);
            with_list(ctx, hwnd, |list| match &mut list.boxes {
                Some((_, boxes)) if font.handle == handle && result as usize <= boxes.len() => boxes.insert(result as usize, measured),
                kept => *kept = None,
            });
        }
        // LVM_SETITEM, LVM_SETITEMTEXT, LVM_DELETEITEM, LVM_DELETEALLITEMS,
        // LVM_SETIMAGELIST, LVM_SETVIEW, WM_SETFONT, LVM_SETITEMCOUNT,
        // LVM_SORTITEMS, LVM_SORTITEMSEX.
        // (And a change of style: LVS_NOLABELWRAP.)
        0x1006 | 0x104C | 0x102E | 0x1074 | 0x1008 | 0x1009 | 0x1003 | 0x108E | 0x0030 | 0x102F | 0x1030 | 0x1051 | 0x007D => with_list(ctx, hwnd, |list| {
            list.widths = None;
            list.boxes = None;
        }),
        _ => {}
    }
}

/// Large icons' labels (`ListView::boxes`), measured in the room the
/// spacing leaves when they are first asked for.
fn label_boxes(ctx: &ApiContext, hwnd: u32, font: &ListFont) -> Vec<LabelBox> {
    if let Some(boxes) = with_list(ctx, hwnd, |list| list.boxes.as_ref().filter(|kept| kept.0 == font.handle && kept.1.len() == list.items.len()).map(|kept| kept.1.clone())) {
        return boxes;
    }
    let widths = icon_widths(ctx, hwnd, font);
    let labels: Vec<Vec<u16>> = with_list(ctx, hwnd, |list| list.items.labels().map(|label| label.map_or_else(Vec::new, <[u16]>::to_vec)).collect());
    let boxes: Vec<LabelBox> = labels.iter().zip(widths).map(|(label, width)| label_box(ctx, hwnd, font, label, width)).collect();
    with_list(ctx, hwnd, |list| list.boxes = Some((font.handle, boxes.clone())));
    boxes
}

/// A large icon's label `text`, `single` wide on one line, as Windows
/// measures it (#975; lv977.c, run 50496805347, the system font, lines
/// of 15): it stays on one line, its text and 4 wide, while its text is
/// no wider than the spacing less 4 (39 of 43: "item 10", 39, is one
/// line 43 wide; 56 of 60: "abcd efghi", 56, one line 60 wide), and
/// with LVS_NOLABELWRAP, whatever its width (111 for "wide label number
/// 0", 107). Wider, it breaks as DrawText's DT_WORDBREAK |
/// DT_EDITCONTROL does in that room (`wrapped_extent`: a word wider than
/// the room in pieces) and is as wide as its widest line and 4 ("wide
/// label", 53: 29 on 2 lines; "one two three four five six seven" in
/// 39: 39 on 6 lines; in 116: 102 on 2); shown on 2 lines at most but
/// for the focused item, and on one when its words do not break
/// ("averyveryverylongsinglewordlabel0", 185, 43 wide on one line of a
/// spacing of 43, on 5 when focused).
fn label_box(ctx: &ApiContext, hwnd: u32, font: &ListFont, text: &[u16], single: i32) -> LabelBox {
    if list_style(ctx, hwnd) & LVS_NOLABELWRAP != 0 {
        return LabelBox { width: single + 4, folded: 0, lines: 0 };
    }
    let (normal, spacing) = with_list(ctx, hwnd, |list| (list.images[0], list.icon_spacing));
    let room = icon_cell_size(LVS_ICON, list_image(ctx, normal, -1).0, 0, 0, spacing, None).0 - 4;
    if single <= room {
        return LabelBox { width: single + 4, folded: 1, lines: 1 };
    }
    let width = |piece: &[u16]| if piece.is_empty() { 0 } else { font.line_width(piece) };
    let (widest, lines) = crate::win32::controls::wrapped_extent(&width, text, room.max(1));
    LabelBox { width: widest + 4, folded: word_lines(&width, text, room).len().min(2) as i32, lines }
}

/// `text` on lines of `room` pixels, broken at its blanks only (a word
/// wider than the room on a line of its own), as DrawText's
/// DT_WORDBREAK breaks it.
fn word_lines(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32) -> Vec<Vec<u16>> {
    let space = u16::from(b' ');
    let mut lines = Vec::new();
    let mut line: Vec<u16> = Vec::new();
    for word in text.split(|u| *u == space) {
        let joined = if line.is_empty() { word.to_vec() } else { [line.as_slice(), &[space], word].concat() };
        if line.is_empty() || width(&joined) <= room {
            line = joined;
        } else {
            lines.push(core::mem::replace(&mut line, word.to_vec()));
        }
    }
    lines.push(line);
    lines
}

/// `text` on lines of `room` pixels as DrawText's DT_WORDBREAK |
/// DT_EDITCONTROL breaks it (`controls::wrapped_extent`'s lines): a word
/// wider than the room in pieces of the characters that fit.
fn piece_lines(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32) -> Vec<Vec<u16>> {
    let space = u16::from(b' ');
    let mut lines = Vec::new();
    let mut line: Vec<u16> = Vec::new();
    for word in text.split(|u| *u == space) {
        let joined = if line.is_empty() { word.to_vec() } else { [line.as_slice(), &[space], word].concat() };
        if width(&joined) <= room {
            line = joined;
            continue;
        }
        if !line.is_empty() {
            lines.push(core::mem::take(&mut line));
        }
        let mut rest = word;
        while width(rest) > room && rest.len() > 1 {
            let fits = (1..rest.len()).take_while(|&n| width(&rest[..n]) <= room).last().unwrap_or(1);
            lines.push(rest[..fits].to_vec());
            rest = &rest[fits..];
        }
        line = rest.to_vec();
    }
    lines.push(line);
    lines
}

/// A line of large and small icons' scroll bars, across and down: half
/// the large icons' spacing, in both views (#927; Windows: 21 of 43 with
/// no image list, 29 with images of 16, 37 with 32, 45 with 48, and 30
/// by 20 after LVM_SETICONSPACING 60 x 40; runs 50468784227 and
/// 50481418143).
fn icon_line(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let (normal, spacing) = with_list(ctx, hwnd, |list| (list.images[0], list.icon_spacing));
    let cell = icon_cell_size(LVS_ICON, list_image(ctx, normal, -1).0, 0, 0, spacing, None);
    ((cell.0 / 2).max(1), (cell.1 / 2).max(1))
}

/// WM_VSCROLL and WM_HSCROLL (#881, #898): the bar's arrows, track and
/// thumb. A report view's vertical line is a row and its page the rows
/// that fit, its horizontal line 6 pixels and its page the client's
/// width; a list view's line is a column and its page the columns that
/// fit; the icons' line is `icon_line` and their page the client's
/// size that way. The thumb's place is the bar's (GetScrollInfo's nTrackPos),
/// not the message's high word: sent SB_THUMBTRACK with a position while
/// nobody drags the thumb, a list view stays where it is. The list moves
/// by as much as the bar's position does, from where it is.
fn scroll_list(ctx: &ApiContext, hwnd: u32, vertical: bool, code: u32) {
    let Some((min, max, pos, page)) = ctx.shared.borrow().gui.window(hwnd).map(|w| w.scroll[vertical as usize]) else { return };
    let (line, turn) = match (view_of(ctx, hwnd), vertical) {
        (LVS_REPORT, true) => (1, visible_rows(ctx, hwnd) as i32),
        (LVS_REPORT, false) => (6, client_size(ctx, hwnd).0),
        (LVS_LIST, false) => (1, (page as i32).max(1)),
        (LVS_ICON | LVS_SMALLICON, true) => (icon_line(ctx, hwnd).1, page as i32),
        (LVS_ICON | LVS_SMALLICON, false) => (icon_line(ctx, hwnd).0, page as i32),
        _ => return,
    };
    let last = user::scroll_position(min, max, page, i32::MAX);
    let target = match code {
        0 => pos - line,
        1 => pos + line,
        2 => pos - turn,
        3 => pos + turn,
        4 | 5 => user::scroll_track_pos(ctx, hwnd, vertical as usize),
        6 => min,
        7 => last,
        _ => pos,
    };
    move_list(ctx, hwnd, vertical, target.clamp(min, last) - pos);
}

/// Move the list by `by` of its bar's units, down or across; its bars
/// follow when they are next brought up to date, which also keeps the
/// list inside its items.
fn move_list(ctx: &ApiContext, hwnd: u32, vertical: bool, by: i32) {
    let view = view_of(ctx, hwnd);
    with_list(ctx, hwnd, |list| {
        match (view, vertical) {
            (LVS_REPORT, true) => {
                list.top = (list.top as i64 + i64::from(by)).max(0) as usize;
                list.synced.0 = list.top.min(i32::MAX as usize) as i32;
            }
            (LVS_REPORT, false) => {
                list.left = list.left.saturating_add(by).max(0);
                list.synced.1 = list.left;
            }
            (LVS_LIST, false) => {
                list.scrolled = list.scrolled.saturating_add(by).max(0);
                list.synced.1 = list.scrolled;
            }
            // (Not kept inside the items: `sync_list_scroll`.)
            (LVS_ICON | LVS_SMALLICON, true) => {
                list.scrolled = list.scrolled.saturating_add(by);
                list.synced.0 = list.scrolled;
            }
            (LVS_ICON | LVS_SMALLICON, false) => {
                list.scrolled_across = list.scrolled_across.saturating_add(by);
                list.synced.1 = list.scrolled_across;
            }
            _ => return,
        }
        let asked = if vertical { &mut list.asked.0 } else { &mut list.asked.1 };
        *asked = asked.saturating_add(by);
    });
    invalidate_control(ctx, hwnd);
}

fn listview_proc_inner(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let count = || with_list(ctx, hwnd, |list| list.items.len());
    // A virtual list (LVS_OWNERDATA) keeps no items, from the start.
    let owner_data = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_OWNERDATA != 0);
    if owner_data && msg != 0x0002 {
        with_list(ctx, hwnd, |list| {
            if !list.items.is_virtual() {
                list.items.set_virtual_count(0);
            }
        });
    }
    match msg {
        // LVM_GETITEMCOUNT
        0x1004 => count() as u32,
        // LVM_INSERTITEMA/W
        0x1007 | 0x104D => {
            let wide = msg == 0x104D;
            let mask = lvi(memory, lparam, 0);
            let index = lvi(memory, lparam, 1) as usize;
            let label = if mask & 1 != 0 { item_text_or_callback(memory, lparam, wide) } else { Some(Vec::new()) };
            let state_mask = lvi(memory, lparam, 4);
            let state = if mask & 8 != 0 { lvi(memory, lparam, 3) & state_mask } else { 0 };
            let item_lparam = if mask & 4 != 0 { lvi(memory, lparam, 8) } else { 0 };
            let image = if mask & LVIF_IMAGE != 0 { lvi(memory, lparam, 7) as i32 } else { -1 };
            // A sorted list: no label the parent gives; the item goes
            // where its label sorts (#712).
            if mask & LVIF_TEXT != 0 && label.is_none() && refuses_callback_label(ctx, hwnd) {
                return u32::MAX;
            }
            let order = label_order(ctx, hwnd);
            if !insert_index_valid(owner_data, order.is_some(), lparam, index as i32, lvi(memory, lparam, 2)) {
                return u32::MAX;
            }
            // Large and small icons added take their places in the room
            // there is before the bars they bring (#977).
            if matches!(view_of(ctx, hwnd), LVS_ICON | LVS_SMALLICON) {
                let ((width, height), top) = (client_size(ctx, hwnd), header_height(ctx, hwnd));
                with_list(ctx, hwnd, |list| {
                    list.room.get_or_insert((width, height - top));
                });
            }
            let at = with_list(ctx, hwnd, |list| {
                let index = match (order, &label) {
                    (Some(descending), Some(label)) if !list.items.is_virtual() => crate::win32::listsort::sorted_place(list.items.labels(), label, descending),
                    _ => index,
                };
                let mut state = state;
                if list.ex_style & LVS_EX_CHECKBOXES != 0 && state & LVIS_STATEIMAGEMASK == 0 {
                    state |= 1 << 12; // unchecked
                }
                let mut item = ListItem { state, lparam: item_lparam, image, ..ListItem::default() };
                item.set_text(0, label);
                let at = list.items.insert(index, item);
                // The selection mark stays on its item.
                if list.mark.is_some_and(|m| m >= at) && !list.items.is_virtual() {
                    list.mark = list.mark.map(|m| m + 1);
                }
                at
            });
            invalidate_control(ctx, hwnd);
            at as u32
        }
        // LVM_SETITEMA/W, LVM_GETITEMA/W
        0x1006 | 0x104C | 0x1005 | 0x104B => {
            let wide = msg == 0x104C || msg == 0x104B;
            let mask = lvi(memory, lparam, 0);
            let index = lvi(memory, lparam, 1) as usize;
            let sub = lvi(memory, lparam, 2) as usize;
            if index >= count() {
                return 0;
            }
            if msg == 0x1006 || msg == 0x104C {
                // A virtual list keeps only its rows' states (LVIF_STATE):
                // the rest is the owner's, as on Windows.
                if mask & !8 != 0 && with_list(ctx, hwnd, |list| list.items.is_virtual()) {
                    return 0;
                }
                // A subitem's text is a column's: past them it fails (its
                // texts were made up to the program's iSubItem, #350).
                if mask & 1 != 0 && !with_list(ctx, hwnd, |list| list.is_subitem(sub)) {
                    return 0;
                }
                let value = (mask & 1 != 0).then(|| item_text_or_callback(memory, lparam, wide));
                // A sorted list's label is never the parent's (#712).
                if sub == 0 && value.as_ref().is_some_and(Option::is_none) && refuses_callback_label(ctx, hwnd) {
                    return 0;
                }
                let relabelled = sub == 0 && value.is_some();
                if let Some(value) = value {
                    with_list(ctx, hwnd, |list| list.items.kept_mut(index).map(|item| item.set_text(sub, value)));
                }
                if mask & 4 != 0 {
                    let value = lvi(memory, lparam, 8);
                    with_list(ctx, hwnd, |list| list.items.kept_mut(index).map(|item| item.lparam = value));
                }
                if mask & LVIF_IMAGE != 0 && sub == 0 {
                    let value = lvi(memory, lparam, 7) as i32;
                    with_list(ctx, hwnd, |list| list.items.kept_mut(index).map(|item| item.image = value));
                }
                if mask & 8 != 0 {
                    let (state, state_mask) = (lvi(memory, lparam, 3), lvi(memory, lparam, 4));
                    set_state(ctx, memory, hwnd, index, state, state_mask);
                }
                if relabelled {
                    resort_label(ctx, hwnd, index);
                }
                invalidate_control(ctx, hwnd);
            } else {
                let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else { return 0 };
                if mask & 1 != 0 {
                    let (va, capacity) = (lvi(memory, lparam, 5), lvi(memory, lparam, 6));
                    let value = display_text(ctx, memory, hwnd, index, sub);
                    put_text(memory, va, capacity, &value, wide);
                }
                if mask & 4 != 0 {
                    set_lvi(memory, lparam, 8, item.lparam);
                }
                if mask & LVIF_IMAGE != 0 {
                    set_lvi(memory, lparam, 7, item.image as u32);
                }
                if mask & 8 != 0 {
                    let state_mask = lvi(memory, lparam, 4);
                    set_lvi(memory, lparam, 3, item.state & state_mask);
                }
            }
            1
        }
        // LVM_DELETEITEM, LVM_DELETEALLITEMS
        0x1008 => {
            if with_list(ctx, hwnd, |list| list.edit.is_some_and(|e| e.item == wparam as usize)) {
                end_label_edit(ctx, memory, hwnd, false);
            }
            let removed = with_list(ctx, hwnd, |list| {
                let removed = list.items.remove(wparam as usize);
                if removed {
                    list.free_slot = 0;
                    let gone = wparam as usize;
                    list.mark = list.mark.and_then(|m| if m == gone { None } else if m > gone { Some(m - 1) } else { Some(m) });
                }
                removed
            });
            invalidate_control(ctx, hwnd);
            u32::from(removed)
        }
        0x1009 => {
            end_label_edit(ctx, memory, hwnd, false);
            with_list(ctx, hwnd, |list| {
                list.items.clear();
                list.top = 0;
                list.mark = None;
                list.free_slot = 0;
                list.room = None;
            });
            invalidate_control(ctx, hwnd);
            1
        }
        // LVM_GETNEXTITEM(start, flags): LVNI_ALL 0, LVNI_FOCUSED 1, LVNI_SELECTED 2
        // LVNI_ABOVE, LVNI_BELOW, LVNI_TOLEFT, LVNI_TORIGHT: the item
        // next to it that way in the view's layout (#764).
        0x100C => {
            use crate::win32::listselect::{LVNI_ABOVE, LVNI_BELOW, LVNI_TOLEFT, LVNI_TORIGHT};
            let direction = lparam & (LVNI_ABOVE | LVNI_BELOW | LVNI_TOLEFT | LVNI_TORIGHT);
            if direction != 0 && lparam & 1 == 0 {
                let total = count();
                if wparam as i32 >= 0 && wparam as usize >= total {
                    return u32::MAX;
                }
                let grid = grid_of(ctx, memory, hwnd);
                let direction = [LVNI_ABOVE, LVNI_BELOW, LVNI_TOLEFT, LVNI_TORIGHT].into_iter().find(|d| direction & d != 0).unwrap_or(0);
                let mut from = (wparam as i32 >= 0).then_some(wparam as usize);
                // The next that way with the state bits asked for.
                loop {
                    let Some(next) = grid.next(from, direction) else { return u32::MAX };
                    if with_list(ctx, hwnd, |list| list.items.state(next).unwrap_or(0) & lparam & 3 == lparam & 3) {
                        return next as u32;
                    }
                    from = Some(next);
                }
            }
            with_list(ctx, hwnd, |list| {
                let start = if wparam as i32 == -1 { 0 } else { wparam as usize + 1 };
                list.items.next(start, lparam & 3).map_or(u32::MAX, |i| i as u32)
            })
        }
        // LVM_ENSUREVISIBLE
        0x1013 => {
            ensure_visible(ctx, hwnd, wparam as usize);
            invalidate_control(ctx, hwnd);
            1
        }
        // LVM_INSERTCOLUMNA/W
        0x101B | 0x1061 => {
            let wide = msg == 0x1061;
            let mask = lvc(memory, lparam, 0);
            let width = if mask & 2 != 0 { lvc(memory, lparam, 2) as i32 } else { 80 };
            let title_va = lvc(memory, lparam, 3);
            let title = if mask & 4 != 0 { text(memory, title_va, wide) } else { Vec::new() };
            let fmt = if mask & 1 != 0 { lvc(memory, lparam, 1) } else { 0 };
            let order = (mask & LVCF_ORDER != 0).then(|| lvc(memory, lparam, 7) as i32);
            // The header (#534), made for the first column if need be.
            let header = ensure_header(ctx, memory, hwnd);
            let at = with_list(ctx, hwnd, |list| {
                let at = (wparam as usize).min(list.columns.len());
                list.columns.insert(at, (title.clone(), width));
                at
            });
            if header != 0 {
                use crate::win32::header::{Change, HDF_STRING, HDI_FORMAT, HDI_ORDER, HDI_TEXT, HDI_WIDTH, HDM_INSERTITEMW};
                // The first column is always left-aligned.
                let fmt = ((if at == 0 { fmt & !3 } else { fmt }) & !(HDF_STRING | 0x600)) | HDF_STRING;
                let mut change = Change { mask: HDI_WIDTH | HDI_TEXT | HDI_FORMAT, text: Some(title), width, fmt, image: -1, ..Change::default() };
                // LVCF_ORDER: its place left to right (#605).
                if let Some(order) = order.filter(|&o| o >= 0) {
                    change.mask |= HDI_ORDER;
                    change.order = order;
                }
                let x64 = memory.ptr_size() == 8;
                let block = user::scratch(ctx, change.room(x64));
                if block != 0 {
                    change.write(memory, block, true);
                    send_header(ctx, memory, header, HDM_INSERTITEMW, at as u32, block);
                    user::free_scratch(ctx, block);
                }
                sync_columns(ctx, hwnd);
            }
            invalidate_control(ctx, hwnd);
            at as u32
        }
        // LVM_GETCOLUMNA/W: what the mask asks of column wparam.
        0x1019 | 0x105F => {
            // The header's, as Windows asks it (it has them first).
            sync_columns(ctx, hwnd);
            let Some((title, width)) = with_list(ctx, hwnd, |list| list.columns.get(wparam as usize).cloned()) else {
                return 0;
            };
            let mask = lvc(memory, lparam, 0);
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::LVCOLUMN, lparam);
            if mask & 0x1 != 0 {
                // LVCF_FMT: the header's (the alignment, an image), else
                // LVCFMT_LEFT.
                let header = header_of(ctx, hwnd);
                let fmt = if header == 0 { 0 } else { crate::win32::header::with_header(ctx, header, |h| h.items.get(wparam as usize).map_or(0, |i| i.fmt)) };
                view.set(memory, 1, fmt & !(crate::win32::header::HDF_STRING | 0x600));
            }
            if mask & 0x2 != 0 {
                view.set(memory, 2, width as u32); // LVCF_WIDTH
            }
            if mask & 0x4 != 0 {
                let (va, capacity) = (lvc(memory, lparam, 3), lvc(memory, lparam, 4));
                put_text(memory, va, capacity, &title, msg == 0x105F); // LVCF_TEXT
            }
            if mask & 0x8 != 0 {
                view.set(memory, 5, wparam); // LVCF_SUBITEM
            }
            if mask & LVCF_ORDER != 0 {
                // Its place left to right (#605).
                let header = header_of(ctx, hwnd);
                let order = if header == 0 { wparam } else { crate::win32::header::with_header(ctx, header, |h| h.order_of(wparam as usize).map_or(wparam, |o| o as u32)) };
                view.set(memory, 7, order);
            }
            1
        }
        // LVM_SETCOLUMNA/W: the title and width.
        0x101A | 0x1060 => {
            let mask = lvc(memory, lparam, 0);
            let title_va = lvc(memory, lparam, 3);
            let title = (mask & 0x4 != 0).then(|| text(memory, title_va, msg == 0x1060));
            let width = (mask & 0x2 != 0).then(|| lvc(memory, lparam, 2) as i32);
            let header = header_of(ctx, hwnd);
            if header != 0 {
                // Through the header (HDM_SETITEM): the parent hears of it
                // (HDN_ITEMCHANGING, HDN_ITEMCHANGED), as on Windows.
                use crate::win32::header::{Change, HDF_STRING, HDI_FORMAT, HDI_TEXT, HDI_WIDTH};
                if with_list(ctx, hwnd, |list| wparam as usize >= list.columns.len()) {
                    return 0;
                }
                let mut change = Change { width: width.unwrap_or(0), ..Change::default() };
                if width.is_some() {
                    change.mask |= HDI_WIDTH;
                }
                if let Some(title) = title {
                    change.mask |= HDI_TEXT;
                    change.text = Some(title);
                }
                if mask & 0x1 != 0 {
                    change.mask |= HDI_FORMAT;
                    let fmt = lvc(memory, lparam, 1);
                    change.fmt = ((if wparam == 0 { fmt & !3 } else { fmt }) & !(HDF_STRING | 0x600)) | HDF_STRING;
                }
                if mask & LVCF_ORDER != 0 {
                    change.mask |= crate::win32::header::HDI_ORDER;
                    change.order = lvc(memory, lparam, 7) as i32;
                }
                return u32::from(change_column(ctx, memory, hwnd, header, wparam as usize, &change));
            }
            let found = with_list(ctx, hwnd, |list| {
                let Some(column) = list.columns.get_mut(wparam as usize) else { return false };
                if let Some(title) = title {
                    column.0 = title;
                }
                if let Some(width) = width {
                    column.1 = width;
                }
                true
            });
            invalidate_control(ctx, hwnd);
            u32::from(found)
        }
        // LVM_GETCOLUMNORDERARRAY(count, int[]), LVM_SETCOLUMNORDERARRAY:
        // the header's order (HDM_GETORDERARRAY, HDM_SETORDERARRAY), as
        // Windows asks it (#605); the columns are drawn and hit in it.
        0x103B | 0x103A => {
            let header = header_of(ctx, hwnd);
            if header == 0 {
                let columns = with_list(ctx, hwnd, |list| list.columns.len());
                if msg == 0x103A || lparam == 0 {
                    return 0;
                }
                for index in 0..(wparam as usize).min(columns) {
                    let _ = memory.write_u32(lparam + 4 * index as u32, index as u32);
                }
                return u32::from(wparam as usize >= columns);
            }
            let hdm = if msg == 0x103B { crate::win32::header::HDM_GETORDERARRAY } else { crate::win32::header::HDM_SETORDERARRAY };
            let done = send_header(ctx, memory, header, hdm, wparam, lparam);
            if msg == 0x103A && done != 0 {
                invalidate_control(ctx, hwnd);
            }
            done
        }
        // LVM_DELETECOLUMN
        0x101C => {
            let removed = with_list(ctx, hwnd, |list| (wparam as usize) < list.columns.len() && {
                list.columns.remove(wparam as usize);
                true
            });
            let header = header_of(ctx, hwnd);
            if removed && header != 0 {
                send_header(ctx, memory, header, crate::win32::header::HDM_DELETEITEM, wparam, 0);
                sync_columns(ctx, hwnd);
            }
            invalidate_control(ctx, hwnd);
            u32::from(removed)
        }
        // LVM_GETCOLUMNWIDTH, LVM_SETCOLUMNWIDTH (LVSCW_AUTOSIZE and
        // LVSCW_AUTOSIZE_USEHEADER measure the texts in the list's font;
        // another width under 0 fills the client)
        // A list view (LVS_LIST) has one width for all its columns
        // (#918; Windows, lvicon927.c, run 50481418143: 96 with no image
        // list and narrow labels; LVM_SETCOLUMNWIDTH 0, 70 answers 1 and
        // the items are 70 apart, whatever their labels; a width of 0,
        // LVSCW_AUTOSIZE and another column answer 0 and change
        // nothing). Large and small icons have none (0).
        0x101D if matches!(view_of(ctx, hwnd), LVS_ICON | LVS_SMALLICON) => 0,
        0x101D if view_of(ctx, hwnd) == LVS_LIST => {
            let font = ListFont::of(ctx, hwnd);
            IconLayout::of(ctx, hwnd, LVS_LIST, &font, &[icon_widest(ctx, hwnd, LVS_LIST, &font)]).cell.0 as u32
        }
        0x101E if matches!(view_of(ctx, hwnd), LVS_ICON | LVS_SMALLICON) => 0,
        0x101E if view_of(ctx, hwnd) == LVS_LIST => {
            let requested = lparam as u16 as i16 as i32;
            if wparam != 0 || requested <= 0 {
                return 0;
            }
            with_list(ctx, hwnd, |list| list.list_column = Some(requested));
            invalidate_control(ctx, hwnd);
            1
        }
        0x101D => {
            sync_columns(ctx, hwnd);
            with_list(ctx, hwnd, |list| list.columns.get(wparam as usize).map(|c| c.1 as u32).unwrap_or(0))
        }
        0x101E => {
            // The width is a short in the low word: WinForms sends
            // MAKELPARAM(LVSCW_AUTOSIZE, 0), 0xFFFF.
            let requested = lparam as u16 as i16 as i32;
            u32::from(set_column_width(ctx, memory, hwnd, wparam as usize, requested))
        }
        // LVM_ARRANGE: large and small icons take their places for the
        // view's size as it is now (#927), in the order of their places
        // (#977).
        0x1016 => {
            // (FALSE in a list and in report view: Windows, lv977.c.)
            if !matches!(view_of(ctx, hwnd), LVS_ICON | LVS_SMALLICON) {
                return 0;
            }
            settle_icons(ctx, hwnd);
            // (LVA_SNAPTOGRID: each to its nearest cell, #989.)
            if wparam == LVA_SNAPTOGRID {
                snap_icons(ctx, hwnd);
                place_icons(ctx, hwnd);
            } else {
                arrange_icons(ctx, hwnd);
            }
            invalidate_control(ctx, hwnd);
            1
        }
        // LVM_GETITEMSPACING(small): the large icons' spacing (65535 a
        // way LVM_SETICONSPACING set to -1), or a small icon's cell
        // (Windows: 43 x 43 and 96 x 16 with no image lists),
        // MAKELONG(cx, cy).
        0x1033 => {
            let font = ListFont::of(ctx, hwnd);
            let view = if wparam != 0 { LVS_SMALLICON } else { LVS_ICON };
            let cell = IconLayout::of(ctx, hwnd, view, &font, &[icon_widest(ctx, hwnd, view, &font)]).cell;
            icon_spacing_answer(ctx, hwnd, view, cell)
        }
        // LVM_SETICONSPACING(0, MAKELONG(cx, cy)): the large icons'
        // spacing, -1 for the image list's again; answers the spacing
        // before (#918; Windows, the same run: 60 x 40 answers 43 x 43
        // with no image list and 75 x 75 with images of 32; four items
        // "It N" in a client area 186 wide are then at 20, 80, 140 and
        // under the first, 40 lower; 0 x 0 changes nothing).
        // The items stay where they are (#977: Windows' rectangles of
        // items at 43 apart are the same after 60 x 40; their icon
        // rectangles narrow to the spacing).
        0x1035 => {
            let font = ListFont::of(ctx, hwnd);
            let was = icon_spacing_answer(ctx, hwnd, LVS_ICON, IconLayout::of(ctx, hwnd, LVS_ICON, &font, &[]).cell);
            settle_icons(ctx, hwnd);
            let (cx, cy) = (lparam as u16 as i16 as i32, (lparam >> 16) as u16 as i16 as i32);
            with_list(ctx, hwnd, |list| {
                for (kept, asked) in [(&mut list.icon_spacing.0, cx), (&mut list.icon_spacing.1, cy)] {
                    if asked == -1 || asked > 0 {
                        *kept = Some(asked);
                    }
                }
            });
            invalidate_control(ctx, hwnd);
            was
        }
        // LVM_FINDITEMA/W(start, LVFINDINFO): the first item after
        // `start` (-1: from the first) with that lParam or text; -1 for
        // none. WinForms finds an item's index so (LVFI_PARAM, its ID).
        0x100D | 0x1053 => {
            let ptr = memory.ptr_size();
            let flags = rd(memory, lparam);
            let wanted_text = (flags & (LVFI_STRING | LVFI_PARTIAL) != 0).then(|| {
                let va = memory.read_ptr(lparam + ptr).unwrap_or(0) as u32;
                text(memory, va, msg == 0x1053)
            });
            let wanted_param = memory.read_ptr(lparam + 2 * ptr).unwrap_or(0) as u32;
            let total = count();
            let start = if wparam as i32 == -1 { 0 } else { wparam as usize + 1 };
            let order: Vec<usize> = if flags & LVFI_WRAP != 0 { (start..total).chain(0..start.min(total)).collect() } else { (start..total).collect() };
            if with_list(ctx, hwnd, |list| list.items.is_virtual()) {
                return u32::MAX;
            }
            for index in order {
                let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else { continue };
                let found = match &wanted_text {
                    Some(wanted) => {
                        // (Case ignored, past ASCII too.)
                        let label = String::from_utf16_lossy(&display_text(ctx, memory, hwnd, index, 0)).to_lowercase();
                        let wanted = String::from_utf16_lossy(wanted).to_lowercase();
                        if flags & LVFI_PARTIAL != 0 { label.starts_with(&wanted) } else { label == wanted }
                    }
                    None => flags & LVFI_PARAM != 0 && item.lparam == wanted_param,
                };
                if found {
                    return index as u32;
                }
            }
            u32::MAX
        }
        // LVM_GETSTRINGWIDTHA/W: a text's width in the list's font.
        0x1011 | 0x1057 => {
            if lparam == 0 {
                return 0;
            }
            let value = text(memory, lparam, msg == 0x1057);
            ListFont::of(ctx, hwnd).extent_width(&value) as u32
        }
        // LVM_GETITEMRECT(item, RECT whose left names the part).
        0x100E => {
            let code = rd(memory, lparam);
            let Some(rect) = item_rects(ctx, memory, hwnd, wparam as usize).and_then(|rects| rects.part(code)) else { return 0 };
            let _ = crate::win32::gdi::write_rect(memory, lparam, rect);
            1
        }
        // LVM_GETSUBITEMRECT(item, RECT: top the subitem, left the part),
        // report view only. Subitem 0 is the item (its bounds the row's).
        0x1038 => {
            let (sub, code) = (rd(memory, lparam + 4) as usize, rd(memory, lparam));
            if view_of(ctx, hwnd) != LVS_REPORT || code > LVIR_SELECTBOUNDS {
                return 0;
            }
            let Some(rects) = item_rects(ctx, memory, hwnd, wparam as usize) else { return 0 };
            let rect = if sub == 0 {
                rects.part(code)
            } else {
                let (columns, top) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.top));
                let row = wparam as i32 - top as i32;
                report_layout(ctx, hwnd, &columns).cell(row, sub).map(|cell| if code == LVIR_ICON { crate::win32::gfx::Rect::new(cell.left, cell.top, cell.left, cell.bottom) } else { cell })
            };
            let Some(rect) = rect else { return 0 };
            let _ = crate::win32::gdi::write_rect(memory, lparam, rect);
            1
        }
        // LVM_HITTEST, LVM_SUBITEMHITTEST(LVHITTESTINFO): the item at its
        // point, or -1.
        0x1012 | 0x1039 => {
            let (x, y) = (rd(memory, lparam) as i32, rd(memory, lparam + 4) as i32);
            let (item, sub, flags) = hit_test(ctx, memory, hwnd, x, y, msg == 0x1039);
            let _ = memory.write_u32(lparam + 8, flags);
            let _ = memory.write_u32(lparam + 12, item as u32);
            if msg == 0x1039 {
                let _ = memory.write_u32(lparam + 16, sub as u32);
            }
            item as u32
        }
        // LVM_SETITEMSTATE (index -1: all), LVM_GETITEMSTATE
        0x102B => {
            let (state, mask) = (lvi(memory, lparam, 3), lvi(memory, lparam, 4));
            if wparam as i32 == -1 && with_list(ctx, hwnd, |list| list.items.is_virtual()) {
                return set_virtual_states(ctx, memory, hwnd, state, mask);
            }
            if wparam as i32 == -1 {
                // Every item: never the focus, nor a selection in an
                // LVS_SINGLESEL list (#744).
                if state & mask & LVIS_FOCUSED != 0 || (state & mask & LVIS_SELECTED != 0 && single_selection(ctx, hwnd)) {
                    return 0;
                }
                let wanted: Vec<_> = (0..count()).map(|i| (i, state, mask)).collect();
                set_states(ctx, memory, hwnd, &wanted);
                return 1;
            }
            set_state(ctx, memory, hwnd, wparam as usize, state, mask);
            1
        }
        // LVM_GETSELECTIONMARK, LVM_SETSELECTIONMARK(0, index): the
        // mark a Shift click's range starts from; the old one (#743).
        0x1042 => with_list(ctx, hwnd, |list| list.mark.map_or(u32::MAX, |m| m as u32)),
        0x1043 => with_list(ctx, hwnd, |list| {
            let old = list.mark.map_or(u32::MAX, |m| m as u32);
            if (-1..list.items.len() as i64).contains(&(lparam as i32 as i64)) {
                list.mark = (lparam as i32 >= 0).then_some(lparam as usize);
            }
            old
        }),
        0x102C => with_list(ctx, hwnd, |list| list.items.state(wparam as usize).map(|state| state & lparam).unwrap_or(0)),
        // LVM_GETITEMTEXTA/W, LVM_SETITEMTEXTA/W
        0x102D | 0x1073 => {
            let sub = lvi(memory, lparam, 2) as usize;
            let value = display_text(ctx, memory, hwnd, wparam as usize, sub);
            let (va, capacity) = (lvi(memory, lparam, 5), lvi(memory, lparam, 6));
            put_text(memory, va, capacity, &value, msg == 0x1073)
        }
        0x102E | 0x1074 => {
            let sub = lvi(memory, lparam, 2) as usize;
            let value = item_text_or_callback(memory, lparam, msg == 0x1074);
            if sub == 0 && value.is_none() && refuses_callback_label(ctx, hwnd) {
                return 0;
            }
            let set = with_list(ctx, hwnd, |list| {
                let column = list.is_subitem(sub);
                match list.items.kept_mut(wparam as usize) {
                    Some(item) if column => {
                        item.set_text(sub, value);
                        true
                    }
                    _ => false,
                }
            });
            if set && sub == 0 {
                resort_label(ctx, hwnd, wparam as usize);
            }
            invalidate_control(ctx, hwnd);
            u32::from(set)
        }
        // LVM_SETEXTENDEDLISTVIEWSTYLE(mask, style), LVM_GETEXTENDEDLISTVIEWSTYLE
        0x1036 => {
            let old = with_list(ctx, hwnd, |list| {
                let old = list.ex_style;
                let mask = if wparam == 0 { u32::MAX } else { wparam };
                list.ex_style = (list.ex_style & !mask) | (lparam & mask);
                if list.ex_style & LVS_EX_CHECKBOXES != 0 {
                    for item in &mut list.items.kept {
                        if item.state & LVIS_STATEIMAGEMASK == 0 {
                            item.state |= 1 << 12;
                        }
                    }
                }
                old
            });
            // Check boxes turned on measure version 6's small icons' rows
            // again (#1087), as their state list does.
            if old & LVS_EX_CHECKBOXES == 0 && with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES != 0) {
                measure_small_rows(ctx, hwnd);
            }
            // LVS_EX_HEADERDRAGDROP is the header's HDS_DRAGDROP (#605).
            let header = header_of(ctx, hwnd);
            let drag = with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_HEADERDRAGDROP != 0);
            if header != 0 {
                if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(header) {
                    let bit = crate::win32::header::HDS_DRAGDROP;
                    window.style = if drag { window.style | bit } else { window.style & !bit };
                }
            }
            // LVS_EX_HEADERINALLVIEWS, LVS_EX_COLUMNOVERFLOW (#627).
            layout_header(ctx, memory, hwnd);
            invalidate_control(ctx, hwnd);
            old
        }
        0x1037 => with_list(ctx, hwnd, |list| list.ex_style),
        // LVM_GETSELECTEDCOUNT, LVM_GETTOPINDEX, LVM_GETCOUNTPERPAGE
        0x1032 => with_list(ctx, hwnd, |list| list.items.selected_count() as u32),
        0x1027 => match view_of(ctx, hwnd) {
            LVS_REPORT => with_list(ctx, hwnd, |list| list.top as u32),
            // (A list view's: the first item of its first column on show.)
            LVS_LIST => {
                let font = ListFont::of(ctx, hwnd);
                let layout = IconLayout::of(ctx, hwnd, LVS_LIST, &font, &[icon_widest(ctx, hwnd, LVS_LIST, &font)]);
                (with_list(ctx, hwnd, |list| list.scrolled) * layout.per_line) as u32
            }
            _ => 0,
        },
        0x1028 => visible_rows(ctx, hwnd) as u32,
        // LVM_SETITEMCOUNT: a list that asks its parent for its items
        // (LVS_OWNERDATA) has that many; others only make room.
        0x102F => {
            let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
            if style & LVS_OWNERDATA != 0 {
                // Only the count is kept (#356); an int's, so a
                // negative one is FALSE.
                let Ok(count) = usize::try_from(wparam as i32) else { return 0 };
                with_list(ctx, hwnd, |list| {
                    list.items.set_virtual_count(count);
                    list.top = list.top.min(count.saturating_sub(1));
                });
                invalidate_control(ctx, hwnd);
                return 1;
            }
            1
        }
        // LVM_SETIMAGELIST(which, list): the old one. LVM_GETIMAGELIST.
        // Small images of another height than the last, or another state
        // list, measure version 6's small icons' rows again (#1087).
        0x1003 => {
            let old = with_list(ctx, hwnd, |list| list.images.get_mut(wparam as usize).map(|slot| core::mem::replace(slot, lparam)));
            let height = list_image(ctx, lparam, -1).0.map_or(0, |i| i.1);
            let measure = match wparam {
                1 => lparam != 0 && with_list(ctx, hwnd, |list| core::mem::replace(&mut list.small_rows.1, height) != height),
                2 => old.is_some_and(|old| old != lparam),
                _ => false,
            };
            if measure {
                measure_small_rows(ctx, hwnd);
            }
            invalidate_control(ctx, hwnd);
            old.unwrap_or(0)
        }
        0x1002 => with_list(ctx, hwnd, |list| list.images.get(wparam as usize).copied().unwrap_or(0)),
        // LVM_SETVIEW (LV_VIEW_ICON..LV_VIEW_LIST; tiles are not drawn),
        // LVM_GETVIEW.
        0x108E => {
            if wparam > LVS_LIST {
                return u32::MAX;
            }
            with_list(ctx, hwnd, |list| {
                if list.view != Some(wparam) {
                    list.scrolled = 0;
                    list.scrolled_across = 0;
                }
                list.view = Some(wparam);
            });
            if wparam == LVS_REPORT {
                ensure_header(ctx, memory, hwnd);
            }
            layout_header(ctx, memory, hwnd);
            invalidate_control(ctx, hwnd);
            1
        }
        0x108F => view_of(ctx, hwnd),
        // LVM_SETBKCOLOR, LVM_SETTEXTCOLOR, LVM_SETTEXTBKCOLOR: kept,
        // drawn in (#609); LVM_GETBKCOLOR and the others: the colour,
        // else the system's (the text's and its background's
        // CLR_DEFAULT).
        0x1001 | 0x1024 | 0x1026 => {
            with_list(ctx, hwnd, |list| {
                *match msg {
                    0x1001 => &mut list.bk_colour,
                    0x1024 => &mut list.text_colour,
                    _ => &mut list.text_bk_colour,
                } = Some(lparam)
            });
            invalidate_control(ctx, hwnd);
            1
        }
        0x1000 => with_list(ctx, hwnd, |list| list.bk_colour).unwrap_or_else(|| crate::win32::gfx::rgb_to_colorref(crate::win32::gdi::sys_color(5))),
        0x1023 => with_list(ctx, hwnd, |list| list.text_colour).unwrap_or(CLR_DEFAULT),
        0x1025 => with_list(ctx, hwnd, |list| list.text_bk_colour).unwrap_or(CLR_DEFAULT),
        // LVM_REDRAWITEMS, LVM_UPDATE: accepted.
        0x1015 | 0x102A => {
            invalidate_control(ctx, hwnd);
            1
        }
        // LVM_SORTITEMS(lParamSort, compare), LVM_SORTITEMSEX (#712).
        0x1030 | 0x1051 => sort_items(ctx, memory, hwnd, lparam, wparam, msg == 0x1051),
        // LVM_GETHEADER: the column header, made in report view (#534).
        0x101F => {
            if view_of(ctx, hwnd) == LVS_REPORT {
                ensure_header(ctx, memory, hwnd)
            } else {
                header_of(ctx, hwnd)
            }
        }
        // LVM_EDITLABELA/W(item): edit its label (-1: end the edit, as
        // losing the focus does); the edit, or 0 (#532).
        0x1017 | 0x1076 => {
            if wparam as i32 == -1 {
                end_label_edit(ctx, memory, hwnd, true);
                return 0;
            }
            begin_label_edit(ctx, memory, hwnd, wparam as usize)
        }
        // LVM_GETEDITCONTROL: the edit while a label is edited.
        0x1018 => with_list(ctx, hwnd, |list| list.edit.map_or(0, |e| e.hwnd)),
        // LVM_CANCELEDITLABEL: the edit ends, its text not taken.
        0x10B3 => {
            end_label_edit(ctx, memory, hwnd, false);
            0
        }
        // LVM_GETCOLUMNDROPDOWNRECT(column, RECT*): its drop-down part's
        // rectangle, as the header gives it (HDM_GETITEMDROPDOWNRECT);
        // FALSE without one (#627).
        0x10A2 => {
            let header = header_of(ctx, hwnd);
            if header == 0 || lparam == 0 {
                return 0;
            }
            send_header(ctx, memory, header, crate::win32::header::HDM_GETITEMDROPDOWNRECT, wparam, lparam)
        }
        // LVM_GETFOCUSEDCOLUMN: the header's focused item while the
        // header has the keyboard focus, else -1 (#627).
        0x10BA => {
            let header = header_of(ctx, hwnd);
            if header == 0 || ctx.shared.borrow().gui.focus_hwnd != header {
                return u32::MAX;
            }
            send_header(ctx, memory, header, crate::win32::header::HDM_GETFOCUSEDITEM, 0, 0)
        }
        // LVM_CREATEDRAGIMAGE(item, &upper left): an image list of the
        // item's icon and label as the list draws them (#723).
        LVM_CREATEDRAGIMAGE => create_drag_image(ctx, memory, hwnd, wparam as usize, lparam),
        // LVM_SCROLL(dx, dy), pixels: a report view goes down by the rows
        // they come to and a list view across by the columns (a part of
        // one counts as one: 40 pixels are 3 rows of 16, 100 are 2
        // columns of 96 and 1 is one), the icons by the pixels (#898).
        0x1014 => {
            let (dx, dy) = (wparam as i32, lparam as i32);
            let whole = |pixels: i32, unit: i32| (pixels.abs() + unit.max(1) - 1) / unit.max(1) * pixels.signum();
            match view_of(ctx, hwnd) {
                LVS_REPORT => {
                    move_list(ctx, hwnd, true, whole(dy, row_height(ctx, hwnd)));
                    move_list(ctx, hwnd, false, dx);
                }
                LVS_LIST => {
                    let font = ListFont::of(ctx, hwnd);
                    let widest = [icon_widest(ctx, hwnd, LVS_LIST, &font)];
                    let column = IconLayout::of(ctx, hwnd, LVS_LIST, &font, &widest).cell.0;
                    move_list(ctx, hwnd, false, whole(dx, column));
                }
                // (Large and small icons go by their bar's position back,
                // and on no further than the bar's last position: Windows,
                // lvicon927.c, run 50481418143: from 29 above the items,
                // the bar at 21, 0,-500 goes to 50 above them, the bar at
                // 0; then 0,5000 to 333, the bar's last, not 283, #978.)
                _ => {
                    for (vertical, by) in [(true, dy), (false, dx)] {
                        let (_, max, pos, page) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0, 0, 0), |w| w.scroll[vertical as usize]);
                        let last = user::scroll_position(0, max, page, i32::MAX);
                        // (The bar counts from the view rectangle's left
                        // or top, #989.)
                        let (origin, start) = with_list(ctx, hwnd, |list| {
                            let rect = list.view_rect.map_or((0, 0, 0, 0), |kept| kept.0);
                            if vertical { (list.scrolled, rect.1) } else { (list.scrolled_across, rect.0) }
                        });
                        let last = last.saturating_add(start);
                        if by <= 0 || origin.saturating_add(by) <= last {
                            move_list(ctx, hwnd, vertical, by);
                            continue;
                        }
                        let to = last.max(origin);
                        with_list(ctx, hwnd, |list| {
                            let (at, synced) = if vertical { (&mut list.scrolled, &mut list.synced.0) } else { (&mut list.scrolled_across, &mut list.synced.1) };
                            *at = to;
                            *synced = to;
                        });
                        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                            w.scroll[vertical as usize].2 = (last - start).max(pos);
                        }
                        invalidate_control(ctx, hwnd);
                    }
                }
            }
            1
        }
        // LVM_GETITEMPOSITION(index, POINT*): where the item is (#977;
        // Windows, lv977.c, run 50496805347): a large or small icon's
        // point (`ListItem::place`, a large icon's image's corner: 21,2
        // in a cell of 43 at 0,0), a list-mode item's cell's corner, a
        // report row's image's (2 and the row's top).
        0x1010 => {
            let total = count();
            if wparam as usize >= total || lparam == 0 {
                return 0;
            }
            let index = wparam as usize;
            let view = view_of(ctx, hwnd);
            let point = if matches!(view, LVS_ICON | LVS_SMALLICON) {
                settle_icons(ctx, hwnd);
                let font = ListFont::of(ctx, hwnd);
                let widths = icon_widths(ctx, hwnd, &font);
                IconLayout::of(ctx, hwnd, view, &font, &widths).point(index)
            } else {
                let Some(rects) = item_rects(ctx, memory, hwnd, index) else { return 0 };
                if view == LVS_REPORT {
                    (rects.icon.left, rects.bounds.top)
                } else {
                    (rects.bounds.left, rects.bounds.top)
                }
            };
            let _ = memory.write_u32(lparam, point.0 as u32);
            let _ = memory.write_u32(lparam + 4, point.1 as u32);
            1
        }
        // LVM_SETITEMPOSITION(index, MAKELPARAM(x, y)) and
        // LVM_SETITEMPOSITION32(index, POINT*): a large or small icon's
        // point, as given (-1,-1 too); the others added then go to the
        // first cells free (`free_slot`), and LVS_AUTOARRANGE arranges
        // the items by their points. TRUE in large and small icons and
        // in report view (where it changes nothing), FALSE in a list
        // and for no such item (Windows, the same run).
        0x100F | 0x1031 => {
            let view = view_of(ctx, hwnd);
            if view == LVS_LIST || wparam as usize >= count() || (msg == 0x1031 && lparam == 0) {
                return 0;
            }
            let point = if msg == 0x1031 {
                let mut word = |at: u32| memory.read_bytes(at, 4).map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                (word(lparam), word(lparam + 4))
            } else {
                (i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16))
            };
            // (The items added and not yet placed take theirs after it:
            // Windows' three items, the first moved to 100,50 before the
            // view shows, are then at 100,50, 21,2 and 64,2.)
            if matches!(view, LVS_ICON | LVS_SMALLICON) && !with_list(ctx, hwnd, |list| list.items.is_virtual()) {
                with_list(ctx, hwnd, |list| {
                    list.free_slot = 0;
                    if let Some(item) = list.items.kept.get_mut(wparam as usize) {
                        item.place = Some(point);
                    }
                });
                settle_icons(ctx, hwnd);
                invalidate_control(ctx, hwnd);
            }
            1
        }
        // LVM_GETORIGIN(POINT): how far large and small icons are
        // scrolled; a report and a list view have none (FALSE).
        0x1029 => {
            if matches!(view_of(ctx, hwnd), LVS_REPORT | LVS_LIST) || lparam == 0 {
                return 0;
            }
            let (across, scrolled) = with_list(ctx, hwnd, |list| (list.scrolled_across, list.scrolled));
            // (Version 6's small icons: 2 above, where their bounds are 2
            // under their points; #1066, lv1066.c, run 50547136013:
            // "origin 0,-2" as made, 0,19 at SB_VERT's 21.)
            let above = if view_of(ctx, hwnd) == LVS_SMALLICON && ctx.shared.borrow().uxtheme.themed { 2 } else { 0 };
            let _ = memory.write_u32(lparam, across as u32);
            let _ = memory.write_u32(lparam + 4, (scrolled - above) as u32);
            1
        }
        // LVM_GETIMAGELIST and the rest: none.
        0x1000..=0x10FF => 0,
        // DI_GETDRAGIMAGE ("ShellGetDragImage", from the source helper's
        // InitializeFromWindow): comctl32 v6 fills the SHDRAGIMAGE with
        // the image of its selected items (#723).
        m if m >= 0xC000 && m == crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, DI_GETDRAGIMAGE) => shell_drag_image(ctx, memory, hwnd, lparam),
        0x000F => {
            paint_list(ctx, memory, hwnd);
            0
        }
        0x0014 => 1, // WM_ERASEBKGND
        // WM_LBUTTONDOWN / WM_LBUTTONDBLCLK: select (Ctrl and Shift
        // select several, #743); the checkbox toggles. A press on an item
        // that moves past the drag rectangle is LVN_BEGINDRAG (#741); one on
        // no item, a marquee (#764).
        0x0201 | 0x0203 => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            // A second click on a selected item's label, in a list that
            // had the focus, edits it unless a double click follows
            // (LVS_EDITLABELS, #532); a double click edits nothing. The
            // wait starts here: Windows' list takes the button's release
            // in a loop of its own inside WM_LBUTTONDOWN, and WinForms
            // never passes WM_LBUTTONUP on to it.
            let had_focus = ctx.shared.borrow().gui.focus_hwnd == hwnd;
            edit_timer(ctx, memory, hwnd, false);
            let editable = msg == 0x0201 && had_focus && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_EDITLABELS != 0);
            let again = if editable {
                let (hit, _, flags) = hit_test(ctx, memory, hwnd, x, y, false);
                let selected = hit >= 0 && with_list(ctx, hwnd, |list| list.items.state(hit as usize).unwrap_or(0) & LVIS_SELECTED != 0);
                (selected && flags & LVHT_ONITEMLABEL != 0).then_some((hit as usize, true))
            } else {
                None
            };
            with_list(ctx, hwnd, |list| list.slow_click = again);
            if again.is_some() {
                edit_timer(ctx, memory, hwnd, true);
            }
            user::set_focus(ctx, memory, hwnd);
            let index = match pressed_item(ctx, memory, hwnd, x, y) {
                Pressed::Scrolled => return 0,
                Pressed::Item(index) => Some(index),
                Pressed::Nothing => None,
            };
            let (ctrl, shift) = (wparam & MK_CONTROL != 0, wparam & MK_SHIFT != 0);
            let Some(index) = index else {
                // No item: the selection goes (but with Ctrl or Shift).
                if !(ctrl || shift) {
                    deselect_all(ctx, memory, hwnd);
                }
                // Dragged past the drag rectangle: a marquee, unless the
                // list keeps one item or its parent refuses it (#764).
                if msg == 0x0201 {
                    let screen = {
                        let shared = ctx.shared.borrow();
                        let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
                        (cx + x, cy + y)
                    };
                    if user::drag_detect(ctx, memory, screen, 0) {
                        with_list(ctx, hwnd, |list| list.slow_click = None);
                        edit_timer(ctx, memory, hwnd, false);
                        if !single_selection(ctx, hwnd) && notify_hdr(ctx, memory, hwnd, LVN_MARQUEEBEGIN) == 0 && is_window(ctx, hwnd) {
                            marquee(ctx, memory, hwnd, (x, y));
                        }
                        return 0;
                    }
                }
                notify_at(ctx, memory, hwnd, if msg == 0x0203 { NM_DBLCLK } else { NM_CLICK }, -1, (x, y));
                return 0;
            };
            let checkboxes = with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES != 0);
            if checkboxes && x < 18 && view_of(ctx, hwnd) == LVS_REPORT {
                let state = with_list(ctx, hwnd, |list| list.items.state(index).unwrap_or(0));
                let checked = (state & LVIS_STATEIMAGEMASK) >> 12 == 2;
                set_state(ctx, memory, hwnd, index, if checked { 1 << 12 } else { 2 << 12 }, LVIS_STATEIMAGEMASK);
            }
            if msg == 0x0203 {
                // The first click selected already; a double click on one
                // of several selected items opens them all.
                if with_list(ctx, hwnd, |list| list.items.state(index).unwrap_or(0) & LVIS_SELECTED == 0) && !(ctrl || shift) {
                    set_selection(ctx, memory, hwnd, index);
                }
                notify_at(ctx, memory, hwnd, NM_DBLCLK, index as i32, (x, y));
                list_notify(ctx, memory, hwnd, LVN_ITEMACTIVATE, index as i32, 0, 0);
                return 0;
            }
            let keep = click_selection(ctx, memory, hwnd, index, wparam);
            // As Windows' list: the button followed until it is let go
            // (a click) or the pointer leaves the drag rectangle (a drag
            // of the selected items).
            let screen = {
                let shared = ctx.shared.borrow();
                let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
                (cx + x, cy + y)
            };
            if user::drag_detect(ctx, memory, screen, 0) {
                with_list(ctx, hwnd, |list| list.slow_click = None);
                edit_timer(ctx, memory, hwnd, false);
                notify_at(ctx, memory, hwnd, LVN_BEGINDRAG, index as i32, (x, y));
                return 0;
            }
            if keep {
                set_selection(ctx, memory, hwnd, index);
            }
            notify_at(ctx, memory, hwnd, NM_CLICK, index as i32, (x, y));
            0
        }
        // WM_RBUTTONDOWN: the item pressed takes the focus (and the
        // selection, unless selected or with Ctrl or Shift); a drag is
        // LVN_BEGINRDRAG (#741), else NM_RCLICK and, unless the parent
        // answers it, WM_CONTEXTMENU, as Windows' list does in its own
        // loop: WM_RBUTTONUP never comes after it.
        0x0204 => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            user::set_focus(ctx, memory, hwnd);
            let index = match pressed_item(ctx, memory, hwnd, x, y) {
                Pressed::Scrolled => return 0,
                Pressed::Item(index) => Some(index),
                Pressed::Nothing => None,
            };
            match index {
                Some(index) => {
                    set_state(ctx, memory, hwnd, index, LVIS_FOCUSED, LVIS_FOCUSED);
                    let selected = with_list(ctx, hwnd, |list| list.items.state(index).unwrap_or(0) & LVIS_SELECTED != 0);
                    if wparam & (MK_CONTROL | MK_SHIFT) == 0 && !selected {
                        set_selection(ctx, memory, hwnd, index);
                    }
                }
                None => deselect_all(ctx, memory, hwnd),
            }
            let screen = {
                let shared = ctx.shared.borrow();
                let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
                (cx + x, cy + y)
            };
            if user::drag_detect(ctx, memory, screen, 1) {
                if let Some(index) = index {
                    notify_at(ctx, memory, hwnd, LVN_BEGINRDRAG, index as i32, (x, y));
                }
                return 0;
            }
            if notify_at(ctx, memory, hwnd, crate::win32::header::NM_RCLICK, index.map_or(-1, |i| i as i32), (x, y)) == 0 && is_window(ctx, hwnd) {
                let (sx, sy) = ctx.shared.borrow().gui.cursor;
                user::send(ctx, memory, hwnd, user::WM_CONTEXTMENU, hwnd, (sx as u32 & 0xFFFF) | (sy as u32) << 16);
            }
            0
        }
        // WM_RBUTTONUP: taken by WM_RBUTTONDOWN's loop (sent by a program
        // after it, it is no second context menu).
        0x0205 => 0,
        // WM_MOUSEWHEEL: three rows a notch in report view; a column in
        // list view; in large and small icons three lines, or as many as
        // leave a line of the page in sight (#898: 63 of a page of 96,
        // 42 of one of 79; run 50468784227).
        0x020A => {
            let delta = (wparam >> 16) as i16 as i32;
            match view_of(ctx, hwnd) {
                LVS_REPORT => {
                    let rows = visible_rows(ctx, hwnd);
                    with_list(ctx, hwnd, |list| {
                        let max = list.items.len().saturating_sub(rows) as i32;
                        list.top = (list.top as i32 - delta / 40).clamp(0, max) as usize;
                    });
                }
                LVS_LIST => move_list(ctx, hwnd, false, -delta / 120),
                _ => {
                    let page = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.scroll[1].3 as i32);
                    let line = icon_line(ctx, hwnd).1;
                    move_list(ctx, hwnd, true, -delta / 120 * (page / line - 1).clamp(1, 3) * line);
                }
            }
            invalidate_control(ctx, hwnd);
            0
        }
        // WM_VSCROLL, WM_HSCROLL: the window's own bars.
        0x0115 | 0x0114 => {
            scroll_list(ctx, hwnd, msg == 0x0115, wparam & 0xFFFF);
            0
        }
        // WM_KEYDOWN: the parent hears of every key (LVN_KEYDOWN: 7-Zip
        // goes up a folder on Backspace); arrows move, Space toggles the
        // checkbox, Enter opens.
        0x0100 => {
            list_key_down(ctx, memory, hwnd, wparam);
            let total = count();
            if total == 0 {
                return 0;
            }
            // F2 edits the focused item's label (LVS_EDITLABELS, #532).
            if wparam == VK_F2 {
                let editable = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_EDITLABELS != 0);
                let focused = with_list(ctx, hwnd, |list| list.items.next(0, LVIS_FOCUSED).or_else(|| list.items.next(0, LVIS_SELECTED)));
                if let (true, Some(index)) = (editable, focused) {
                    begin_label_edit(ctx, memory, hwnd, index);
                }
                return 0;
            }
            let current = with_list(ctx, hwnd, |list| list.items.next(0, LVIS_SELECTED));
            // Enter opens the selected item.
            if wparam == 0x0D {
                list_notify(ctx, memory, hwnd, NM_RETURN, current.map_or(-1, |c| c as i32), 0, 0);
                if let Some(index) = current {
                    list_notify(ctx, memory, hwnd, LVN_ITEMACTIVATE, index as i32, 0, 0);
                }
                return 0;
            }
            // The keys move from the focused item (#743), through the
            // view's layout (#764): a grid's rows and columns, a page.
            let focused = with_list(ctx, hwnd, |list| list.items.next(0, LVIS_FOCUSED)).or(current);
            let next = match wparam {
                0x21..=0x28 => {
                    // (A mirrored list's Left and Right the other way
                    // round, #845.)
                    let mirrored = ctx.shared.borrow().gui.window(hwnd).is_some_and(user::rtl::mirrored);
                    let Some(next) = grid_of(ctx, memory, hwnd).key(crate::win32::listselect::turned(wparam, mirrored), focused) else { return 0 };
                    next
                }
                // Space: the focused item's checkbox toggles, and it is
                // selected (Ctrl+Space: toggled).
                0x20 => {
                    let Some(index) = focused else { return 0 };
                    if with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES != 0) {
                        let state = with_list(ctx, hwnd, |list| list.items.state(index).unwrap_or(0));
                        let checked = (state & LVIS_STATEIMAGEMASK) >> 12 == 2;
                        set_state(ctx, memory, hwnd, index, if checked { 1 << 12 } else { 2 << 12 }, LVIS_STATEIMAGEMASK);
                    }
                    index
                }
                _ => return user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
            };
            if Some(next) != focused || wparam == 0x20 {
                key_selection(ctx, memory, hwnd, next, wparam == 0x20);
            }
            0
        }
        // WM_GETDLGCODE: the arrow keys belong to the list.
        0x0087 => 0x1,
        0x0007 | 0x0008 => {
            invalidate_control(ctx, hwnd);
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        0x0002 => {
            edit_timer(ctx, memory, hwnd, false);
            ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().list_views.remove(&hwnd);
            0
        }
        // WM_CREATE: a report view makes its header (#534).
        0x0001 => {
            if view_of(ctx, hwnd) == LVS_REPORT {
                ensure_header(ctx, memory, hwnd);
            }
            0
        }
        // WM_SIZE, WM_STYLECHANGED: the header follows.
        0x0005 | 0x007D => {
            layout_header(ctx, memory, hwnd);
            invalidate_control(ctx, hwnd);
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_THEMECHANGED (SetWindowTheme sends it) measures version 6's
        // small icons' rows again while the list has check boxes, whose
        // state list follows the theme; WM_SETTINGCHANGE of the icon
        // title font, or of nothing named, while the list has its own
        // font (none set; #1087, lv1087b and lv1087c).
        0x031A | 0x001A => {
            let measure = match msg {
                0x031A => with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_CHECKBOXES != 0),
                _ => (wparam == SPI_SETICONTITLELOGFONT || (wparam == 0 && lparam == 0)) && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.font == 0),
            };
            if measure {
                measure_small_rows(ctx, hwnd);
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_SETFONT: the header and an open edit take it too; version
        // 6's small icons' rows are measured again (#1087).
        0x0030 => {
            let result = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            measure_small_rows(ctx, hwnd);
            let header = header_of(ctx, hwnd);
            let edit = with_list(ctx, hwnd, |list| list.edit.map_or(0, |e| e.hwnd));
            for child in [header, edit] {
                if child != 0 {
                    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(child) {
                        window.font = wparam;
                    }
                    invalidate_control(ctx, child);
                }
            }
            layout_header(ctx, memory, hwnd);
            invalidate_control(ctx, hwnd);
            result
        }
        // WM_NOTIFY from the header (#534).
        0x004E => {
            let header = header_of(ctx, hwnd);
            let from = if lparam == 0 { 0 } else { crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, lparam).get32(memory, 0) };
            if header != 0 && from == header {
                return header_notification(ctx, memory, hwnd, lparam);
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_COMMAND from the label's edit: losing the focus ends the
        // edit (its text kept); the rest goes to the parent.
        0x0111 => {
            let edit = with_list(ctx, hwnd, |list| list.edit.map_or(0, |e| e.hwnd));
            if edit == 0 || lparam != edit {
                return user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            }
            if wparam >> 16 == EN_KILLFOCUS {
                end_label_edit(ctx, memory, hwnd, true);
                return 0;
            }
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            if parent != 0 { user::send(ctx, memory, parent, msg, wparam, lparam) } else { 0 }
        }
        // WM_TIMER: a slow second click on a label edits it.
        0x0113 if wparam == EDIT_TIMER => {
            edit_timer(ctx, memory, hwnd, false);
            if let Some((index, true)) = with_list(ctx, hwnd, |list| list.slow_click.take()) {
                if ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_EDITLABELS != 0) {
                    begin_label_edit(ctx, memory, hwnd, index);
                }
            }
            0
        }
        // WM_LBUTTONUP (when a program passes it on): let go off the
        // label clicked again, it is not edited.
        0x0202 => {
            if let Some((index, true)) = with_list(ctx, hwnd, |list| list.slow_click) {
                let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
                let (hit, _, flags) = hit_test(ctx, memory, hwnd, x, y, false);
                if hit != index as i32 || flags & LVHT_ONITEMLABEL == 0 {
                    with_list(ctx, hwnd, |list| list.slow_click = None);
                    edit_timer(ctx, memory, hwnd, false);
                }
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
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
        arg_count(name).or_else(|| crate::win32::commctrl::arg_count(name)).or_else(|| crate::win32::taskdialog::arg_count(name)).map(Some)
    }

    fn named32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, _dll: &str, name: &str, args: &[u32], _caller: u32) -> crate::win32::dlls::Answer<ApiOutcome> {
        if arg_count(name).is_some() {
            return Some(dispatch(ctx, memory, name, args));
        }
        if crate::win32::taskdialog::arg_count(name).is_some() {
            return Some(crate::win32::taskdialog::dispatch(ctx, memory, name, args));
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
mod tests {

    /// #822, as Windows (run 50310332519 of the MIRROR guest):
    /// PSH_RTLREADING makes the sheet WS_EX_RTLREADING, not mirrored.
    #[test]
    fn psh_rtlreading_makes_the_sheet_read_right_to_left_and_does_not_mirror_it() {
        assert_eq!(super::sheet_ex_style(0), 0x0001_0000);
        assert_eq!(super::sheet_ex_style(0x800), 0x0001_2000);
        assert_eq!(super::sheet_ex_style(0x800) & 0x0040_0000, 0, "no WS_EX_LAYOUTRTL");
    }
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_common_controls_reach_it_through_the_dll_registry() {
        // The common controls register with the core (#401): COMCTL32's
        // functions by name from any DLL and by ordinal, its image lists
        // in the process's leaf state, its window classes' procedures.
        use crate::kernel::{memory::AsDyn, pe::ImportName};
        use crate::win32::nt6::testing::{call32, x86};
        let (ctx, mut m) = x86();
        assert_eq!(crate::win32::arg_count("COMCTL32.dll", &ImportName::Ordinal(17)), Some(0));
        assert_eq!(crate::win32::arg_count("comctl32.dll", &ImportName::ByName("ImageList_Create".into())), Some(5));
        assert_eq!(crate::win32::arg_count("COMCTL32.dll", &ImportName::ByName("PropertySheetA".into())), Some(1));
        // Windows Forms on the .NET Framework looks ImageList_WriteEx up
        // with GetProcAddress to tell comctl32 6 (visual styles) from 5
        // (#458): found by a 32-bit program and a 64-bit one, with
        // ImageList_ReadEx; a function comctl32 has not got is not.
        for (name, count) in [("ImageList_WriteEx", 3), ("ImageList_ReadEx", 4)] {
            let import = ImportName::ByName(name.into());
            assert_eq!(crate::win32::arg_count("comctl32.dll", &import), Some(count), "{name}");
            assert_eq!(crate::win32::x64::arg_count(&ctx, "comctl32.dll", &import), Some(count), "{name} (64-bit)");
            assert!(crate::win32::has_implementation("comctl32.dll", &import), "{name}");
        }
        assert_eq!(crate::win32::arg_count("comctl32.dll", &ImportName::ByName("ImageList_NoSuchFunction".into())), None);
        let list = call32(&ctx, &mut m, "COMCTL32.dll", "ImageList_Create", &[16, 16, 0, 1, 1]) as u32;
        assert_ne!(list, 0);
        assert!(ctx.shared.borrow().ext.find::<crate::win32::commctrl::ImageLists>().is_some_and(|lists| lists.contains_key(&list)));
        assert_eq!(call32(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetImageCount", &[list]), 0);
        assert!(crate::win32::dlls::registry::window_proc(&ctx, &mut AsDyn(&mut m), "OTW_NoSuchProc", 0, 0, 0, 0).is_none());
        assert!(ctx.shared.borrow().gui.ext.find::<Controls>().is_none(), "no control yet");
    }

    /// #510: a sheet's frame takes its first page's font (and DS_SHELLFONT
    /// with it), so that the frame is measured in the pages' dialog units;
    /// a first page naming no font leaves the frame in MS Sans Serif 8.
    #[test]
    fn a_property_sheet_frame_takes_its_first_pages_font() {
        let page = |style: u32, font: Option<(u16, &str)>| DialogTemplate {
            style,
            ex_style: 0,
            x: 0,
            y: 0,
            cx: 100,
            cy: 50,
            class: None,
            title: Vec::new(),
            title_wide: Vec::new(),
            font: font.map(|(points, face)| TemplateFont { point_size: points, weight: 0, italic: false, charset: 1, face: face.as_bytes().to_vec() }),
            items: Vec::new(),
        };
        let (style, font) = frame_font(Some(&page(0x4000_0000 | controls::DS_SHELLFONT, Some((8, "MS Shell Dlg")))));
        let font = font.unwrap();
        assert_eq!((style, font.point_size, font.face.as_slice()), (controls::DS_SHELLFONT, 8, &b"MS Shell Dlg"[..]));
        let (style, font) = frame_font(Some(&page(controls::DS_SETFONT, Some((8, "MS Sans Serif")))));
        assert_eq!((style, font.unwrap().face.as_slice()), (controls::DS_SETFONT, &b"MS Sans Serif"[..]));
        // #545: a page in the system font (no DS_SETFONT) has its frame in
        // it too, so both take the system font's base units.
        let (style, font) = frame_font(Some(&page(0, None)));
        assert_eq!((style, font.is_none()), (0, true));
        assert_eq!(frame_font(None).1.unwrap().face, b"MS Sans Serif");
    }

    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    fn list(ctx: &ApiContext, style: u32) -> u32 {
        let hwnd = 0x200;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            class: "SysListView32".into(),
            style,
            width: 300,
            height: 200,
            ..Default::default()
        });
        hwnd
    }

    #[test]
    fn small_icons_lay_out_left_to_right_and_lists_top_to_bottom() {
        // WinForms' ListView, View.SmallIcon with a 16x16 ImageList (#171).
        // (#976; Windows, lvicon927.c, run 50481418143: small icons are 96
        // and their image apart, whatever their labels, and the image and
        // a pixel high: 112 x 17, 128 x 33, and 96 x 16 with no image
        // list.)
        let none = (None, None);
        let cell = icon_cell_size(LVS_SMALLICON, Some((16, 16)), 30, ROW_HEIGHT, none, None);
        assert_eq!(cell, (112, 17));
        assert_eq!(icon_cell_size(LVS_SMALLICON, Some((32, 32)), 300, ROW_HEIGHT, none, None), (128, 33));
        assert_eq!(icon_cell_size(LVS_SMALLICON, None, 300, ROW_HEIGHT, none, None), (96, 16));
        // A list view's column as measured on leaving large icons.
        assert_eq!(icon_cell_size(LVS_SMALLICON, Some((16, 16)), 300, ROW_HEIGHT, none, Some(67)), (67, 17));
        assert_eq!(icon_cell(0, 2, false, cell), crate::win32::gfx::Rect::sized(0, 0, cell.0, cell.1));
        assert_eq!(icon_cell(1, 2, false, cell).left, cell.0, "beside the first");
        assert_eq!(icon_cell(2, 2, false, cell).top, cell.1, "two to a row");
        assert_eq!(icon_cell(1, 2, true, cell).top, cell.1, "a list goes down");
        assert_eq!(icon_cell(2, 2, true, cell).left, cell.0, "then right");
        // Large icons: SM_CXICONSPACING, or what LVM_SETICONSPACING said.
        assert_eq!(icon_cell_size(LVS_ICON, Some((32, 32)), 30, ROW_HEIGHT, none, None), (75, 75));
        assert_eq!(icon_cell_size(LVS_ICON, None, 30, ROW_HEIGHT, (Some(60), None), None), (60, 43));
        // A list view's column: the widest label and 12, 96 at least,
        // and its image; or what LVM_SETCOLUMNWIDTH said.
        assert_eq!(icon_cell_size(LVS_LIST, None, 30, 16, none, None), (96, 16));
        assert_eq!(icon_cell_size(LVS_LIST, Some((16, 16)), 30, 16, none, None), (112, 17));
        assert_eq!(icon_cell_size(LVS_LIST, None, 283, 16, none, None), (295, 16));
        assert_eq!(icon_cell_size(LVS_LIST, None, 283, 16, none, Some(70)), (70, 16));
        // A taller row of text (a TrueType font's) makes the cells taller.
        assert_eq!(icon_cell_size(LVS_SMALLICON, Some((16, 16)), 30, 21, none, None).1, 21);
    }

    #[test]
    fn a_list_keeps_its_image_lists_view_and_item_images() {
        // LVM_SETIMAGELIST(LVSIL_SMALL), items with LVIF_IMAGE; a list in
        // an icon view has no column header, and a click picks the item
        // whose cell it is in.
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = list(&ctx, LVS_SMALLICON);
        let images = 0x00A1_0001;
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(images, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1003, 1, images), 0, "no list before");
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1002, 1, 0), images);
        let item = 0x1000;
        for (index, label) in [b"One\0", b"Two\0"].iter().enumerate() {
            memory.write_bytes(0x1100 + index as u32 * 16, &label[..]).unwrap();
            let lvitem = crate::win32::x64::View::new(&mut memory, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, 1 | LVIF_IMAGE), (1, index as u32), (5, 0x1100 + index as u32 * 16), (7, index as u32 + 1)] {
                lvitem.set(&mut memory, field, value);
            }
            listview_proc(&ctx, &mut memory, hwnd, 0x1007, 0, item);
        }
        let lvitem = crate::win32::x64::View::new(&mut memory, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, LVIF_IMAGE), (1, 1), (7, 0)] {
            lvitem.set(&mut memory, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1005, 0, item), 1);
        assert_eq!(lvi(&mut memory, item, 7), 2, "LVM_GETITEM: the second item's image");
        assert_eq!(header_height(&ctx, hwnd), 0, "no header in small icon view");
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x108F, 0, 0), LVS_SMALLICON);
        // A click in the second item's cell (right of the first) is on it.
        let cell = icon_cell_size(LVS_SMALLICON, Some((16, 16)), user::text_width(b"Two").max(user::text_width(b"One")), ROW_HEIGHT, (None, None), None);
        let second = icon_cell(1, client_size(&ctx, hwnd).0 / cell.0, false, cell);
        assert_eq!(second.top, 0, "beside the first");
        assert_eq!(icon_item_at(&ctx, &mut memory, hwnd, LVS_SMALLICON, second.left + 3, second.top + 3), Some(1));
        assert_eq!(icon_item_at(&ctx, &mut memory, hwnd, LVS_SMALLICON, 3, 3), Some(0));
        assert_eq!(icon_item_at(&ctx, &mut memory, hwnd, LVS_SMALLICON, 5, 150), None);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x108E, LVS_REPORT, 0), 1, "LVM_SETVIEW");
        assert_eq!(header_height(&ctx, hwnd), HEADER_HEIGHT);
    }

    #[test]
    fn callback_texts_are_kept_apart() {
        let mut item = ListItem::default();
        item.set_text(0, None);
        item.set_text(2, Some(units("size")));
        assert!(item.is_callback(0));
        assert!(!item.is_callback(2));
        assert_eq!(item.texts[2], &units("size")[..]);
        item.set_text(0, Some(units("name")));
        assert!(!item.is_callback(0));
        // A subitem never given a text is asked for, as on Windows.
        assert!(item.is_callback(1));
        assert!(!ListItem::default().is_callback(0));
    }

    #[test]
    fn items_inserted_with_text_callbacks() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = list(&ctx, 0x1); // LVS_REPORT
        // LVM_INSERTITEMW: mask LVIF_TEXT, item 0, pszText LPSTR_TEXTCALLBACK.
        let item = 0x2_0000;
        for (offset, value) in [(0, 1), (4, 0), (20, LPSTR_TEXTCALLBACK)] {
            memory.write_u32(item + offset, value);
        }
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x104D, 0, item), 0);
        let kept = with_list(&ctx, hwnd, |list| list.items.get(0).unwrap());
        assert!(kept.is_callback(0));
        // A plain text is kept and given back as it is.
        let text = 0x2_0100;
        memory.write_bytes(text, b"7-Zip\0");
        for (offset, value) in [(0, 1), (4, 1), (20, text)] {
            memory.write_u32(item + offset, value);
        }
        listview_proc(&ctx, &mut memory, hwnd, 0x1007, 0, item);
        assert_eq!(display_text(&ctx, &mut memory, hwnd, 1, 0), &units("7-Zip")[..]);
    }

    #[test]
    fn owner_data_lists_have_the_count_they_are_given() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = list(&ctx, 0x1 | LVS_OWNERDATA);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102F, 4, 0), 1); // LVM_SETITEMCOUNT
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 4); // LVM_GETITEMCOUNT
        assert!(with_list(&ctx, hwnd, |list| (0..4).all(|i| list.items.get(i).is_some_and(|i| i.is_callback(0) && i.is_callback(3)))));
        assert!(with_list(&ctx, hwnd, |list| list.items.get(4).is_none()));
        // The count is an int: a negative one is FALSE, and the list
        // keeps its count.
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102F, u32::MAX, 0), 0);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 4);
        // A virtual list keeps no text (LVM_SETITEMTEXT, LVM_SETITEM with
        // LVIF_TEXT): FALSE, as on Windows.
        let item = 0x2_0000;
        let text = 0x2_0100;
        memory.write_bytes(text, b"x\0");
        for (offset, value) in [(0, 1), (4, 0), (8, 0x7FFF_FFFF), (20, text)] {
            memory.write_u32(item + offset, value);
        }
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102E, 0, item), 0); // LVM_SETITEMTEXTA
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1006, 0, item), 0); // LVM_SETITEMA
        assert!(with_list(&ctx, hwnd, |list| list.items.get(0).is_some_and(|i| i.texts.is_empty())));
        // A list that keeps its items only makes room.
        let ctx = ApiContext::default();
        let hwnd = list(&ctx, 0x1);
        listview_proc(&ctx, &mut memory, hwnd, 0x102F, 4, 0);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 0);
    }

    /// LVITEM with only LVIF_STATE: `state` under `mask`.
    fn state_item(memory: &mut Sparse, state: u32, mask: u32) -> u32 {
        let item = 0x3_0000;
        for (offset, value) in [(0, 8), (12, state), (16, mask)] {
            memory.write_u32(item + offset, value);
        }
        item
    }

    /// A virtual list's selected ranges (#765).
    fn selected_ranges(ctx: &ApiContext, hwnd: u32) -> Vec<(usize, usize)> {
        with_list(ctx, hwnd, |list| list.items.virtual_rows.as_ref().map(|rows| rows.selected.iter().collect()).unwrap_or_default())
    }

    #[test]
    fn a_virtual_list_of_100_million_rows_keeps_only_its_count_and_states() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = list(&ctx, 0x1 | LVS_OWNERDATA);
        // #356: a hundred million rows, and nothing kept a row.
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102F, 100_000_000, 0), 1);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 100_000_000);
        assert!(with_list(&ctx, hwnd, |list| list.items.kept.capacity() == 0 && list.items.states().is_empty()));
        // Selecting a row far down keeps its state, and only its.
        let item = state_item(&mut memory, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, 99_999_998, item), 1); // LVM_SETITEMSTATE
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102C, 99_999_998, LVIS_SELECTED), LVIS_SELECTED); // LVM_GETITEMSTATE
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1032, 0, 0), 1); // LVM_GETSELECTEDCOUNT
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x100C, u32::MAX, 2), 99_999_998); // LVM_GETNEXTITEM(LVNI_SELECTED)
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x100C, 5, 0), 6); // LVNI_ALL
        // Selecting and focusing another adds it to the selection and
        // takes the focus (#744).
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, 7, item), 1);
        assert_eq!(with_list(&ctx, hwnd, |list| list.items.states()), vec![(7, LVIS_SELECTED | LVIS_FOCUSED)], "the focus kept a row");
        assert_eq!(selected_ranges(&ctx, hwnd), [(7, 8), (99_999_998, 99_999_999)], "the selection in ranges (#765)");
        // A row deleted above them moves them up; one inserted is the last.
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1008, 3, 0), 1); // LVM_DELETEITEM
        assert_eq!(with_list(&ctx, hwnd, |list| list.items.states()), vec![(6, LVIS_SELECTED | LVIS_FOCUSED)]);
        assert_eq!(selected_ranges(&ctx, hwnd), [(6, 7), (99_999_997, 99_999_998)]);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 99_999_999);
        let blank = state_item(&mut memory, 0, 0);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1007, 0, blank), 99_999_999); // LVM_INSERTITEMA
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 100_000_000);
        // Every row (-1) selected: one range of them all (#765); the
        // focus on every row is FALSE; clearing is done to the rows that
        // have a state.
        let all = state_item(&mut memory, LVIS_SELECTED, LVIS_SELECTED);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, u32::MAX, all), 1);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1032, 0, 0), 100_000_000);
        assert_eq!(selected_ranges(&ctx, hwnd), [(0, 100_000_000)]);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x100C, 41, 2), 42, "LVNI_SELECTED from 41");
        let focus = state_item(&mut memory, LVIS_FOCUSED, LVIS_FOCUSED);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, u32::MAX, focus), 0);
        let none = state_item(&mut memory, 0, LVIS_SELECTED);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, u32::MAX, none), 1);
        assert_eq!(with_list(&ctx, hwnd, |list| list.items.states()), vec![(6, LVIS_FOCUSED)]);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1032, 0, 0), 0);
        // A smaller count drops the states past it.
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102F, 5, 0), 1);
        assert!(with_list(&ctx, hwnd, |list| list.items.states().is_empty()));
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102C, 6, u32::MAX), 0);
    }
    /// A GDI font of this face and height (a LOGFONT's lfHeight).
    fn font_handle(ctx: &ApiContext, face: &str, height: i32) -> u32 {
        let lf = crate::win32::gdi::LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: face.as_bytes().to_vec() };
        ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf))
    }

    /// DejaVu Sans at 16 pixels, as a GDI font and as the TrueType font
    /// it is; None (the test skips) without it in the fonts folder.
    fn dejavu(ctx: &ApiContext) -> Option<(u32, crate::win32::ttfont::Font)> {
        let handle = font_handle(ctx, "DejaVu Sans", -16);
        let font = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).filter(|f| f.face.win_family == "DejaVu Sans");
        if font.is_none() {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        }
        Some((handle, font?))
    }

    /// Put a NUL-terminated string at `va` (a text's address is above
    /// 64K); its address.
    fn put(memory: &mut Sparse, va: u32, text: &[u8]) -> u32 {
        memory.write_bytes(va, &[text, b"\0"].concat());
        va
    }

    /// A report view in `font` with columns (title, width) and rows of
    /// texts (the item's, then its subitems').
    fn report(ctx: &ApiContext, memory: &mut Sparse, font: u32, columns: &[(&[u8], i32)], rows: &[&[&[u8]]]) -> u32 {
        let hwnd = list(ctx, LVS_REPORT);
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().font = font;
        let (column, item) = (0x4000, 0x4100);
        for (index, (title, width)) in columns.iter().enumerate() {
            let text = put(memory, 0x5_0000 + 0x40 * index as u32, title);
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::LVCOLUMN, column);
            for (field, value) in [(0, 0x2 | 0x4), (2, *width as u32), (3, text)] {
                view.set(memory, field, value);
            }
            listview_proc(ctx, memory, hwnd, 0x101B, index as u32, column);
        }
        for (index, texts) in rows.iter().enumerate() {
            for (sub, value) in texts.iter().enumerate() {
                let text = put(memory, 0x6_0000 + 0x40 * (index * 8 + sub) as u32, value);
                for (field, value) in [(0, 1), (1, index as u32), (2, sub as u32), (5, text)] {
                    crate::win32::x64::View::new(memory, &crate::win32::x64::LVITEM, item).set(memory, field, value);
                }
                listview_proc(ctx, memory, hwnd, if sub == 0 { 0x1007 } else { 0x102E }, index as u32, item);
            }
        }
        hwnd
    }

    /// LVM_GETITEMRECT (or LVM_GETSUBITEMRECT for `sub`) of `part`.
    fn item_rect(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, index: u32, sub: Option<u32>, part: u32) -> Option<crate::win32::gfx::Rect> {
        let rect = 0x7000;
        for (offset, value) in [(0, part), (4, sub.unwrap_or(0)), (8, 0), (12, 0)] {
            memory.write_u32(rect + offset, value);
        }
        let ok = listview_proc(ctx, memory, hwnd, if sub.is_some() { 0x1038 } else { 0x100E }, index, rect);
        let at = |memory: &mut Sparse, offset: u32| memory.read_u32(rect + offset).unwrap() as i32;
        (ok != 0).then(|| crate::win32::gfx::Rect::new(at(memory, 0), at(memory, 4), at(memory, 8), at(memory, 12)))
    }

    /// LVM_HITTEST (LVM_SUBITEMHITTEST with `subitems`) at (x, y): the
    /// item, the subitem and the flags.
    fn hit(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, x: i32, y: i32, subitems: bool) -> (i32, i32, u32) {
        let info = 0x7100;
        for (offset, value) in [(0, x as u32), (4, y as u32), (8, 0), (12, 0), (16, 0x55)] {
            memory.write_u32(info + offset, value);
        }
        let item = listview_proc(ctx, memory, hwnd, if subitems { 0x1039 } else { 0x1012 }, 0, info) as i32;
        assert_eq!(memory.read_u32(info + 12).unwrap() as i32, item);
        (item, memory.read_u32(info + 16).unwrap() as i32, memory.read_u32(info + 8).unwrap())
    }

    #[test]
    fn ellipsize_keeps_what_fits_before_the_dots() {
        // Every character 5 wide: "..." is 15.
        let width = |t: &[u16]| 5 * t.len() as i32;
        assert_eq!(ellipsize(&units("abcdef"), 30, width), &units("abcdef")[..], "it fits");
        assert_eq!(ellipsize(&units("abcdef"), 29, width), &units("ab...")[..], "two and the dots in 29");
        assert_eq!(ellipsize(&units("abcdef"), 10, width), &units("...")[..], "nothing fits before the dots");
        assert_eq!(ellipsize(&units(""), 0, width), &units("")[..]);
    }

    /// #525: a report view given a TrueType font (WinForms' Segoe UI)
    /// measures with it: its rows are the font's height and a pixel (the
    /// small icon's 16 at least), its header the font's and a border;
    /// LVM_GETSTRINGWIDTH is GetTextExtentPoint32's width; an item's
    /// label (LVM_GETITEMRECT) runs to its column's end and its selection
    /// is its text's width and 4; hit tests find the label's text, a
    /// subitem's cell, the whole row with LVS_EX_FULLROWSELECT; autosized
    /// columns are the widest text and Windows' padding. A raster font
    /// keeps the bitmap face's measures.
    #[test]
    fn a_report_view_in_a_truetype_font_measures_rows_items_and_strings() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let Some((handle, font)) = dejavu(&ctx) else { return };
        let hwnd = report(&ctx, &mut memory, handle, &[(b"Name", 100), (b"Size", 60)], &[&[b"il", b"Mmm"], &[b"Wide name", b"12 KB"]]);
        let height = font.text_metrics().height;
        let (row, header) = (height.max(16) + 1, height + 4);
        assert_eq!((row_height(&ctx, hwnd), header_height(&ctx, hwnd)), (row, header));
        assert_eq!(visible_rows(&ctx, hwnd), ((200 - header) / row) as usize);
        let text = put(&mut memory, 0x7_2000, b"Mmm");
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1011, 0, text) as i32, font.ansi_width(b"Mmm"), "LVM_GETSTRINGWIDTHA");
        assert_eq!(font.ansi_width(b"Mmm"), 13 + 2 * 15, "DejaVu Sans at 16, as Windows hints it (#888): M 13, m 15");
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1011, 0, 0), 0);
        let il = font.ansi_width(b"il");
        use crate::win32::gfx::Rect;
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 0, None, LVIR_SELECTBOUNDS), Some(Rect::new(2, header, 2 + il + 4, header + row)));
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1, None, LVIR_LABEL), Some(Rect::new(2, header + row, 100, header + 2 * row)));
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1, None, LVIR_BOUNDS), Some(Rect::new(0, header + row, 160, header + 2 * row)));
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 2, None, LVIR_BOUNDS), None, "past the items");
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1, Some(1), LVIR_BOUNDS), Some(Rect::new(100, header + row, 160, header + 2 * row)), "LVM_GETSUBITEMRECT");
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1, Some(0), LVIR_BOUNDS), Some(Rect::new(0, header + row, 160, header + 2 * row)), "subitem 0: the row");
        // Hit tests, the second row's last pixel row included.
        assert_eq!(hit(&ctx, &mut memory, hwnd, 4, header + 2 * row - 1, false), (1, 0x55, LVHT_ONITEMLABEL));
        assert_eq!(hit(&ctx, &mut memory, hwnd, 2 + il + 6, header + 2, false), (-1, 0x55, LVHT_NOWHERE), "past the label's text");
        assert_eq!(hit(&ctx, &mut memory, hwnd, 120, header + 2, false).0, -1, "a subitem is not the item");
        assert_eq!(hit(&ctx, &mut memory, hwnd, 120, header + 2, true), (0, 1, LVHT_ONITEMLABEL), "LVM_SUBITEMHITTEST");
        assert_eq!(hit(&ctx, &mut memory, hwnd, 4, header + 2 * row + 1, false).2, LVHT_NOWHERE, "below the items");
        assert_eq!(hit(&ctx, &mut memory, hwnd, -1, 5, false), (-1, 0x55, LVHT_TOLEFT));
        listview_proc(&ctx, &mut memory, hwnd, 0x1036, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT);
        assert_eq!(hit(&ctx, &mut memory, hwnd, 120, header + 2, false), (0, 0x55, LVHT_ONITEMLABEL), "the whole row");
        // Autosized columns: the widest text and 12 (the first column's
        // and 8); with the header, the header's text and 12 when wider;
        // the last column the rest.
        let widest = font.ansi_width(b"Mmm").max(font.ansi_width(b"12 KB"));
        listview_proc(&ctx, &mut memory, hwnd, 0x101E, 1, LVSCW_AUTOSIZE as u32);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x101D, 1, 0) as i32, widest + TRAILING_LABEL_PADDING);
        listview_proc(&ctx, &mut memory, hwnd, 0x101E, 0, LVSCW_AUTOSIZE_USEHEADER as u32);
        let first = (font.ansi_width(b"Wide name") + TRAILING_ITEM_PADDING).max(font.ansi_width(b"Name") + TRAILING_HEADER_PADDING);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x101D, 0, 0) as i32, first);
        listview_proc(&ctx, &mut memory, hwnd, 0x101E, 1, LVSCW_AUTOSIZE_USEHEADER as u32);
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x101D, 1, 0) as i32, 300 - first);
        // A raster font keeps the bitmap face.
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().font = font_handle(&ctx, "MS Sans Serif", -11);
        assert_eq!((row_height(&ctx, hwnd), header_height(&ctx, hwnd)), (ROW_HEIGHT, HEADER_HEIGHT));
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1011, 0, text) as i32, user::text_width(b"Mmm"));
    }

    /// #886, as Windows (LABELS and LABELS6 guests, run 50394543470 and
    /// the one after it, DejaVu Sans 16, "nnnnn mm nnnnnn" 150 wide and
    /// "AVATAR To office" 136 by GetTextExtentPoint32W): a column fitted
    /// to its items is the widest and 8 (158), a subitem column the
    /// widest and 12 (12 for none); fitted to its header the header's
    /// text and 12 (162; 148 for the kerned one, in both versions); the
    /// last column takes the rest of the list's window (its border
    /// included), no less than its header needs. Version 6's fitted
    /// column is no narrower than 25. A list-mode item's label is its
    /// text and 12 wide, a small-icon one's its text and 4.
    #[test]
    fn fitted_columns_and_an_items_label_have_the_room_windows_gives_them() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let Some((handle, font)) = dejavu(&ctx) else { return };
        let plain: &[u8] = b"nnnnn mm nnnnnn";
        assert_eq!((font.ansi_width(plain), font.ansi_width(b"AVATAR To office"), font.ansi_width(b"x")), (150, 136, 10), "as on Windows");
        let hwnd = report(&ctx, &mut memory, handle, &[(plain, 30), (b"AVATAR To office", 30)], &[&[plain, b""], &[b"x", b""]]);
        let fitted = |memory: &mut Sparse, hwnd: u32, column: u32, mode: i32| {
            listview_proc(&ctx, memory, hwnd, 0x101E, column, mode as u32);
            listview_proc(&ctx, memory, hwnd, 0x101D, column, 0) as i32
        };
        let window = ctx.shared.borrow().gui.window(hwnd).unwrap().width;
        for themed in [false, true] {
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            assert_eq!(fitted(&mut memory, hwnd, 0, LVSCW_AUTOSIZE), 158, "version 6: {themed}");
            assert_eq!(fitted(&mut memory, hwnd, 1, LVSCW_AUTOSIZE), if themed { 25 } else { 12 }, "an empty subitem");
            assert_eq!(fitted(&mut memory, hwnd, 0, LVSCW_AUTOSIZE_USEHEADER), 162);
            assert_eq!(fitted(&mut memory, hwnd, 1, LVSCW_AUTOSIZE_USEHEADER), (window - 162).max(148), "the last: the rest, or its header");
            listview_proc(&ctx, &mut memory, hwnd, 0x101E, 0, 40);
            assert_eq!(fitted(&mut memory, hwnd, 1, LVSCW_AUTOSIZE_USEHEADER), window - 40);
        }
        // The window's width, whatever its border leaves.
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style |= 0x0080_0000;
        assert_eq!(fitted(&mut memory, hwnd, 1, LVSCW_AUTOSIZE_USEHEADER), window - 40);
        // A narrow text (a list of its own).
        let ctx = ApiContext::default();
        let Some((handle, _)) = dejavu(&ctx) else { return };
        let narrow = report(&ctx, &mut memory, handle, &[(b"A", 30), (b"B", 30)], &[&[b"x"]]);
        ctx.shared.borrow_mut().uxtheme.themed = true;
        assert_eq!(listview_proc(&ctx, &mut memory, narrow, 0x101E, 0, LVSCW_AUTOSIZE as u32), 1);
        assert_eq!(listview_proc(&ctx, &mut memory, narrow, 0x101D, 0, 0), 25, "version 6");
        ctx.shared.borrow_mut().uxtheme.themed = false;
        listview_proc(&ctx, &mut memory, narrow, 0x101E, 0, LVSCW_AUTOSIZE as u32);
        assert_eq!(listview_proc(&ctx, &mut memory, narrow, 0x101D, 0, 0), 18, "version 5");
        // The labels of a list-mode and of a small-icon item.
        let ctx = ApiContext::default();
        let Some((handle, _)) = dejavu(&ctx) else { return };
        let icons = report(&ctx, &mut memory, handle, &[], &[&[plain]]);
        let kerned = crate::win32::gdi::font_draw_text_width(&ctx, handle, &units("AVATAR To office")).unwrap();
        assert_eq!(kerned, 128, "DT_CALCRECT's, as on Windows");
        for (view, room) in [(LVS_LIST, 12), (LVS_SMALLICON, 4)] {
            listview_proc(&ctx, &mut memory, icons, 0x108E, view, 0);
            let label = item_rect(&ctx, &mut memory, icons, 0, None, LVIR_LABEL).unwrap();
            assert_eq!(label.width(), 150 + room, "view {view}");
            // (A small icon's label goes past its cell of 96: #976.)
            let cell = IconLayout::of(&ctx, icons, view, &ListFont::of(&ctx, icons), &[150]).cell_of(0);
            assert!(view == LVS_SMALLICON || label.right <= cell.right, "the label inside its cell: {label:?} in {cell:?}");
        }
    }

    /// #525: LVM_FINDITEM finds an item by its lParam (WinForms asks it
    /// for an item's index, then that item's rectangle and hit tests),
    /// or by its text, whole or its start, after `start`, around with
    /// LVFI_WRAP; -1 for none. LVM_SETCOLUMNWIDTH takes its width from
    /// the low word, as WinForms' MAKELPARAM(LVSCW_AUTOSIZE, 0) gives it.
    #[test]
    fn find_item_by_param_or_text_and_column_widths_in_the_low_word() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = report(&ctx, &mut memory, 0, &[(b"Name", 100), (b"Size", 60)], &[&[b"One", b"1"], &[b"Two", b"22"], &[b"Three", b"333"]]);
        for index in 0..3 {
            let item = state_item(&mut memory, 0, 0);
            for (field, value) in [(0, 4), (1, index), (8, 100 + index)] {
                crate::win32::x64::View::new(&mut memory, &crate::win32::x64::LVITEM, item).set(&mut memory, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1006, 0, item), 1, "LVM_SETITEMA lParam");
        }
        let info = 0x7_3000;
        let find = |memory: &mut Sparse, flags: u32, text: &[u8], param: u32, start: u32| {
            let va = put(memory, 0x7_4000, text);
            for (offset, value) in [(0, flags), (4, va), (8, param)] {
                memory.write_u32(info + offset, value);
            }
            listview_proc(&ctx, memory, hwnd, 0x100D, start, info) as i32
        };
        assert_eq!(find(&mut memory, LVFI_PARAM, b"", 102, u32::MAX), 2);
        assert_eq!(find(&mut memory, LVFI_PARAM, b"", 107, u32::MAX), -1);
        assert_eq!(find(&mut memory, LVFI_STRING, b"two", 0, u32::MAX), 1, "no case");
        assert_eq!(find(&mut memory, LVFI_PARTIAL | LVFI_STRING, b"T", 0, 1), 2, "after the start");
        assert_eq!(find(&mut memory, LVFI_PARTIAL | LVFI_STRING, b"T", 0, 2), -1);
        assert_eq!(find(&mut memory, LVFI_PARTIAL | LVFI_STRING | LVFI_WRAP, b"T", 0, 2), 1, "around");
        listview_proc(&ctx, &mut memory, hwnd, 0x101E, 1, 0xFFFF);
        let widest = ["1", "22", "333"].iter().map(|t| user::text_width(t.as_bytes())).max().unwrap();
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x101D, 1, 0) as i32, widest + TRAILING_LABEL_PADDING, "0xFFFF is LVSCW_AUTOSIZE");
    }

    /// #866: which of a list's texts are DrawText's lines (kerned, with
    /// the font's ligatures) and which TextOut's, as Windows has them
    /// (LABELS and LABELS6 guests, run 50367668728, "AVATAR To office" in
    /// DejaVu Sans 16, DT_CALCRECT 128 and GetTextExtentPoint32W 136): a
    /// list view's and a header's in comctl32 version 6 only, an icon
    /// view's labels in both, a tree view's in neither; and
    /// LVM_GETSTRINGWIDTH's and LVSCW_AUTOSIZE's width is
    /// GetTextExtentPoint32W's whichever.
    #[test]
    fn a_lists_text_is_draw_texts_line_where_windows_draws_it_so() {
        let ctx = ApiContext::default();
        let Some((handle, _)) = dejavu(&ctx) else { return };
        let text = units("AVATAR To office");
        let extent = crate::win32::ttfont::font_text_width(&ctx, handle, &text);
        let drawn = crate::win32::gdi::font_draw_text_width(&ctx, handle, &text).unwrap();
        assert!(drawn < extent, "the line is kerned: {drawn} for {extent}");
        for (k, class) in ["SysListView32", "SysHeader32", "SysTreeView32", "syslistview32"].into_iter().enumerate() {
            let hwnd = 0x500 + k as u32 * 4;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: class.into(), font: handle, ..Default::default() });
            let lines = class != "SysTreeView32";
            for themed in [false, true] {
                ctx.shared.borrow_mut().uxtheme.themed = themed;
                let font = ListFont::of(&ctx, hwnd);
                assert_eq!(font.lines, themed && lines, "{class}, version 6: {themed}");
                assert_eq!(font.width(&text), if themed && lines { drawn } else { extent }, "{class}, version 6: {themed}");
                assert_eq!(font.extent_width(&text), extent);
                assert_eq!(font.line_width(&text), drawn);
                // An icon view's label, and a custom draw's font in the
                // same list.
                assert_eq!(ListFont::of(&ctx, hwnd).drawn().width(&text), drawn);
                assert_eq!(ListFont::of_handle(&ctx, handle).like(&font).lines, font.lines);
                // A cut text is measured as it is drawn.
                let room = drawn + 2;
                assert_eq!(font.fit(&text, room) == text, themed && lines || extent <= room, "{class}, version 6: {themed}");
            }
        }
        ctx.shared.borrow_mut().uxtheme.themed = false;
        // The bitmap face has one line.
        let face = ListFont::of_handle(&ctx, 0).drawn();
        assert_eq!(face.line_width(&text), face.extent_width(&text));
    }

    /// #525: a report view's texts are cut with an ellipsis to their
    /// column (DT_END_ELLIPSIS), in the TrueType font's widths or the
    /// bitmap face's, and clipped to it; texts that fit are whole. The
    /// header's titles too.
    #[test]
    fn column_texts_are_cut_with_an_ellipsis_to_their_column() {
        let ctx = ApiContext::default();
        let Some((handle, truetype)) = dejavu(&ctx) else { return };
        let columns: Vec<(Vec<u16>, i32)> = vec![(units("A very long title"), 70), (units("Size"), 60)];
        let mut item = ListItem::default();
        item.set_text(0, Some(units("Wide name that does not fit")));
        item.set_text(1, Some(units("Mmmmmmmmm")));
        let mut short = ListItem::default();
        short.set_text(0, Some(units("il")));
        short.set_text(1, Some(units("12")));
        for font in [ListFont { ctx: ctx.clone(), handle, truetype: Some(truetype.clone()), lines: false }, ListFont { ctx: ctx.clone(), handle: 0, truetype: None, lines: false }] {
            let layout = ReportLayout::in_order(font.header_height(), font.row_height(None), &columns, 300);
            let texts = report_texts(&layout, &font, &[item.clone(), short.clone()], false, true);
            let shown: Vec<&[u16]> = texts.iter().map(|t| &t.text[..]).collect();
            assert_eq!(texts.len(), 2 + 2 + 2, "two titles, two rows of two");
            for text in &texts {
                assert!(font.width(&text.text) <= text.clip.right - text.x || text.text == units("..."), "{:?} fits its column", String::from_utf16_lossy(&text.text));
            }
            for cut in [0, 2, 3] {
                assert!(shown[cut].ends_with(&units("...")) && shown[cut].len() > 3, "{:?} is cut", String::from_utf16_lossy(shown[cut]));
            }
            assert_eq!(&shown[1..2], [&units("Size")[..]]);
            assert_eq!(&shown[4..], [&units("il")[..], &units("12")[..]]);
            // Each text in its own column, its rows a row apart.
            assert_eq!((texts[2].clip.left, texts[2].clip.right, texts[3].clip.left, texts[3].clip.right), (2, 68, 70, 128));
            assert_eq!(texts[4].clip.top - texts[2].clip.top, layout.row_height);
            assert_eq!(texts[2].clip.top, layout.header);
        }
    }

    /// #525: a list's text in a TrueType font is drawn with its face
    /// (as ExtTextOut draws it: as wide as it measures) and cut at its
    /// cell.
    #[test]
    fn list_texts_in_a_truetype_font_are_drawn_with_it_and_clipped() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let Some((handle, font)) = dejavu(&ctx) else { return };
        let list_font = ListFont { ctx: ctx.clone(), handle, truetype: Some(font.clone()), lines: false };
        let target = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Bitmap(crate::win32::gdi::Bitmap { surface: crate::win32::gfx::Surface::new(120, 40, 24), dib: None }));
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
        let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
        call(&mut memory, "SelectObject", &[hdc, target]);
        call(&mut memory, "PatBlt", &[hdc, 0, 0, 120, 40, 0x00FF_0062]); // WHITENESS
        use crate::win32::gfx::Rect;
        let texts = [
            ListText { x: 2, y: 2, text: units("Mmm"), clip: Rect::new(0, 0, 120, 20), color: 0 },
            ListText { x: 2, y: 21, text: units("Mmm"), clip: Rect::new(0, 20, 20, 40), color: 0 },
        ];
        draw_list_texts(&ctx, &mut memory, hdc, &list_font, &texts);
        let shared = ctx.shared.borrow();
        let s = shared.gdi.bitmap_surface(target).unwrap();
        let ink = |rows: core::ops::Range<i32>| -> Vec<i32> { (0..120).filter(|&x| rows.clone().any(|y| s.get(x, y).is_some_and(|p| p & 0xFF < 0x80))).collect() };
        let whole = ink(0..20);
        let width = font.ansi_width(b"Mmm");
        assert!(whole.first().is_some_and(|&x| x >= 2) && whole.last().is_some_and(|&x| x < 2 + width && x >= 2 + width - 4), "Mmm drawn {whole:?}, {width} wide");
        let cut = ink(20..40);
        assert!(!cut.is_empty() && cut.iter().all(|&x| x < 20), "the cut one stops at its cell: {cut:?}");
    }

    /// #525: an icon view in a TrueType font makes its labels
    /// (LVM_GETITEMRECT) as wide as their text and 4, and its rows as
    /// high as the font's; a hit test finds the image and the label.
    /// (#976: small icons' cells are 96 and the image wide, the image at
    /// the cell's left, the label right of it; two to a row of 300.)
    #[test]
    fn an_icon_view_in_a_truetype_font_measures_its_labels() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let Some((handle, font)) = dejavu(&ctx) else { return };
        let hwnd = report(&ctx, &mut memory, handle, &[], &[&[b"One"], &[b"Mmm"], &[b"il"]]);
        listview_proc(&ctx, &mut memory, hwnd, 0x108E, LVS_SMALLICON, 0);
        let images = 0x00A1_0002;
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(images, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
        listview_proc(&ctx, &mut memory, hwnd, 0x1003, 1, images);
        let cell = 96 + 16;
        let row = font.text_metrics().height.max(16) + 1;
        use crate::win32::gfx::Rect;
        let second = item_rect(&ctx, &mut memory, hwnd, 1, None, LVIR_LABEL).unwrap();
        assert_eq!(second, Rect::new(cell + 16, 0, cell + 16 + font.ansi_width(b"Mmm") + 4, row));
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 2, None, LVIR_ICON), Some(Rect::new(0, row, 16, 2 * row)));
        assert_eq!(hit(&ctx, &mut memory, hwnd, second.left + 3, 5, false).0, 1);
        assert_eq!(hit(&ctx, &mut memory, hwnd, cell + 4, 5, false), (1, 0x55, LVHT_ONITEMICON));
        assert_eq!(hit(&ctx, &mut memory, hwnd, second.right + 1, 5, false).2, LVHT_NOWHERE, "past the label, in the cell");
        assert_eq!(icon_item_at(&ctx, &mut memory, hwnd, LVS_SMALLICON, second.right + 1, 5), Some(1), "a click in the cell picks it");
    }


    // ── The header (#534) and label editing (#532), as a program sees them ──

    const PARENT_PROC: u32 = 0x40_9000;
    const PARENT: u32 = 0x100;
    /// OTW's procedures' addresses here.
    const PROCS: [(u32, &str); 10] = [
        (0x7000_0300, "OTW_ListViewProc"),
        (0x7000_0304, "OTW_HeaderProc"),
        (0x7000_0308, "OTW_EditProc"),
        (0x7000_030C, "OTW_LabelEditProc"),
        (0x7000_0310, "OTW_DateTimeProc"),
        (0x7000_0314, "OTW_MonthCalProc"),
        (0x7000_0318, "OTW_UpDownProc"),
        (0x7000_031C, "OTW_UpDownBuddyProc"),
        (0x7000_0320, "OTW_SubclassProc"),
        (0x7000_0324, "OTW_TreeViewProc"),
    ];

    /// A notification as the parent read it: its code, then for
    /// NMLISTVIEW iItem and iSubItem, for NMHEADER iItem and its HDITEM's
    /// width (-1 without one), for NMLVDISPINFO iItem and lParam and its
    /// text (None for a NULL pszText).
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Seen(i32, i32, i32, Option<String>);

    /// The memory of a program whose window (`PARENT`) holds the list: its
    /// procedure records the WM_NOTIFYs it is sent, reading them in the
    /// process's layout, and answers `answers[code]` (else 0).
    struct Program {
        memory: crate::win32::nt6::testing::Sparse,
        seen: Vec<Seen>,
        answers: std::collections::HashMap<i32, u32>,
        /// What the parent does when told a code: (code, what) run with
        /// the window's own memory (none: nothing).
        commands: Vec<(u32, u32, u32, u32)>,
        /// NM_CUSTOMDRAW's answers by draw stage (#607).
        draw_answers: std::collections::HashMap<u32, u32>,
        /// A list's NM_CUSTOMDRAW (#609): the colours (clrText,
        /// clrTextBk) the parent sets at a stage and subitem, and the
        /// stages, items and subitems whose answer is CDRF_SKIPDEFAULT.
        draw_colours: std::collections::HashMap<(u32, u32), (u32, u32)>,
        draw_skips: Vec<(u32, i32, u32)>,
        /// HDN_GETDISPINFO's answer: the text, image and mask flags added.
        dispinfo: (String, i32, u32),
        /// NM_CUSTOMDRAW: the uItemState the parent leaves at a stage
        /// (#620).
        draw_states: std::collections::HashMap<u32, u32>,
        /// The WM_DRAWITEMs seen: CtlType, CtlID, itemID, itemState,
        /// hwndItem, rcItem, itemData.
        drawn: Vec<(u32, u32, u32, u32, u32, crate::win32::gfx::Rect, u32)>,
        /// The WM_VSCROLLs and WM_HSCROLLs seen: the message, wParam,
        /// lParam (an up-down's, #635).
        scrolls: Vec<(u32, u32, u32)>,
        /// LVM_SORTITEMS(EX)'s calls of `COMPARE_PROC` (#712): its
        /// arguments; it answers by `compare` (else 0) and fails (None)
        /// from call `compare_fails_at` on.
        compares: Vec<(u32, u32, u32)>,
        compare: Option<fn(u32, u32, u32) -> i32>,
        compare_fails_at: usize,
        /// A desktop is attached (modal loops wait for input, #741), and
        /// how often they waited.
        host: bool,
        waits: u32,
        /// The WM_CONTEXTMENUs the parent was sent: wParam, lParam.
        context_menus: Vec<(u32, u32)>,
    }

    /// A program's PFNLVCOMPARE (#712).
    const COMPARE_PROC: u32 = 0x40_9800;

    impl Program {
        fn new(ptr_size: u32) -> Self {
            Self { memory: crate::win32::nt6::testing::Sparse::new(ptr_size), seen: Vec::new(), answers: Default::default(), commands: Vec::new(), draw_answers: Default::default(), draw_colours: Default::default(), draw_skips: Vec::new(), dispinfo: Default::default(), drawn: Vec::new(), draw_states: Default::default(), scrolls: Vec::new(), compares: Vec::new(), compare: None, compare_fails_at: usize::MAX, host: false, waits: 0, context_menus: Vec::new() }
        }

        /// The NM_CUSTOMDRAWs seen, and forget all (#609).
        fn take_drawn(&mut self) -> Vec<Seen> {
            self.take().into_iter().filter(|s| s.0 == -12).collect()
        }

        /// The notifications seen but LVN_ITEMCHANGED (selection), and
        /// forget them.
        fn take(&mut self) -> Vec<Seen> {
            let seen = core::mem::take(&mut self.seen);
            seen.into_iter().filter(|s| s.0 != LVN_ITEMCHANGED as i32).collect()
        }
    }

    impl GuestMemory for Program {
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
        fn has_host(&self) -> bool {
            self.host
        }
        fn pump(&mut self, _block: bool) {
            self.waits += 1;
            assert!(self.waits < 100, "waited for input that will not come");
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            if func == COMPARE_PROC {
                assert_eq!(args.len(), 3, "compare(lParam1, lParam2, lParamSort)");
                if self.compares.len() >= self.compare_fails_at {
                    return None;
                }
                self.compares.push((args[0], args[1], args[2]));
                return Some(self.compare.map_or(0, |f| f(args[0], args[1], args[2])) as u32);
            }
            assert_eq!(func, PARENT_PROC);
            let (msg, wparam, lparam) = (args[1], args[2], args[3]);
            if msg == WM_COMMAND {
                self.commands.push((args[0], msg, wparam, lparam));
            }
            if msg == 0x0114 || msg == 0x0115 {
                self.scrolls.push((msg, wparam, lparam));
            }
            if msg == 0x007B {
                self.context_menus.push((wparam, lparam));
            }
            use crate::win32::x64::{View, LVITEM, NMHDR, NMLISTVIEW};
            if msg == 0x002B {
                let dis = View::new(&self.memory, &crate::win32::x64::DRAWITEMSTRUCT, lparam);
                let rect = crate::win32::gdi::read_rect(self, dis.at(7)).unwrap();
                let fields: Vec<u32> = [0, 1, 2, 4, 5, 8].iter().map(|&f| dis.get32(self, f)).collect();
                self.drawn.push((fields[0], fields[1], fields[2], fields[3], fields[4], rect, fields[5]));
                return Some(1);
            }
            if msg != WM_NOTIFY {
                return Some(0);
            }
            let x64 = self.memory.ptr_size() == 8;
            let code = View::new(&self.memory, &NMHDR, lparam).get32(self, 2) as i32;
            let seen = match code {
                // NM_CUSTOMDRAW: the stage, the item, and its rectangle,
                // state and lParam; answered by stage.
                -12 => {
                    use crate::win32::header::{NMCUSTOMDRAW, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE};
                    let view = View::new(&self.memory, &NMCUSTOMDRAW, lparam);
                    let stage = view.get32(self, NMCD_STAGE);
                    let r = crate::win32::gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
                    let more = format!("{} {} {} {} {} {:x}", r.left, r.top, r.right, r.bottom, view.get32(self, NMCD_STATE), view.get32(self, NMCD_LPARAM));
                    let item = view.get32(self, NMCD_ITEM) as i32;
                    // A list's subitem stages: iSubItem too (#609).
                    let lv = View::new(&self.memory, &NMLVCUSTOMDRAW, lparam);
                    let sub = if stage & CDDS_SUBITEM != 0 { lv.get32(self, NMLV_SUBITEM) } else { 0 };
                    let more = if stage & CDDS_SUBITEM != 0 { format!("{more} sub {sub}") } else { more };
                    self.seen.push(Seen(code, stage as i32, item, Some(more)));
                    if let Some(&(text, back)) = self.draw_colours.get(&(stage, sub)) {
                        lv.set(self, NMLV_TEXT, text);
                        lv.set(self, NMLV_TEXTBK, back);
                    }
                    if let Some(&state) = self.draw_states.get(&stage) {
                        view.set(self, NMCD_STATE, state);
                    }
                    let skip = if self.draw_skips.contains(&(stage, item, sub)) { crate::win32::header::CDRF_SKIPDEFAULT } else { 0 };
                    return Some(self.draw_answers.get(&stage).copied().unwrap_or(0) | skip);
                }
                // HDN_FILTERBTNCLICK (#608): the item and the button's
                // rectangle (NMHDFILTERBTNCLICK).
                -313 => {
                    let view = View::new(&self.memory, &crate::win32::header::NMHDFILTERBTNCLICK, lparam);
                    let r = crate::win32::gdi::read_rect(self, view.at(5)).unwrap();
                    let item = view.get32(self, 4) as i32;
                    self.seen.push(Seen(code, item, r.left, Some(format!("{} {} {} {}", r.left, r.top, r.right, r.bottom))));
                    return Some(self.answers.get(&code).copied().unwrap_or(0));
                }
                // HDN_GETDISPINFO: answered with `dispinfo`.
                -309 | -329 => {
                    use crate::win32::header::{NMHDDISPINFO, NMHDI_IMAGE, NMHDI_ITEM, NMHDI_MASK, NMHDI_TEXT, NMHDI_CCH};
                    let view = View::new(&self.memory, &NMHDDISPINFO, lparam);
                    let (item, mask) = (view.get32(self, NMHDI_ITEM) as i32, view.get32(self, NMHDI_MASK));
                    let (text, image, extra) = self.dispinfo.clone();
                    let (at, capacity) = (view.get32(self, NMHDI_TEXT), view.get32(self, NMHDI_CCH));
                    assert!(capacity as usize > text.len());
                    if code == -329 {
                        self.memory.write_bytes(at, &crate::win32::nt6::testing::wide(&text)).unwrap();
                    } else {
                        self.memory.write_bytes(at, &[text.as_bytes(), b"\0"].concat()).unwrap();
                    }
                    view.set(self, NMHDI_IMAGE, image as u32);
                    view.set(self, NMHDI_MASK, mask | extra);
                    Seen(code, item, mask as i32, None)
                }
                // HDN_ITEMKEYDOWN (#619): the item and the key (iButton).
                -317 => {
                    let view = View::new(&self.memory, &crate::win32::header::NMHEADER, lparam);
                    Seen(code, view.get32(self, crate::win32::header::NMH_ITEM) as i32, view.get32(self, crate::win32::header::NMH_BUTTON) as i32, None)
                }
                -399..=-300 => {
                    let view = View::new(&self.memory, &crate::win32::header::NMHEADER, lparam);
                    let item = view.get32(self, crate::win32::header::NMH_ITEM) as i32;
                    let pitem = view.get32(self, crate::win32::header::NMH_PITEM);
                    let width = if pitem == 0 {
                        -1
                    } else {
                        // The width, or the order (HDN_ENDDRAG).
                        let hditem = View::new(&self.memory, &crate::win32::header::HDITEM, pitem);
                        let mask = hditem.get32(self, 0);
                        if mask & 1 != 0 {
                            hditem.get32(self, 1) as i32
                        } else if mask & 0x80 != 0 {
                            hditem.get32(self, 8) as i32
                        } else if mask == 0x4 {
                            // The format (HDN_ITEMSTATEICONCLICK, #608).
                            hditem.get32(self, 5) as i32
                        } else {
                            -1
                        }
                    };
                    Seen(code, item, width, None)
                }
                // NM_RELEASEDCAPTURE, NM_SETFOCUS, NM_KILLFOCUS,
                // DTN_DROPDOWN, DTN_CLOSEUP: a plain NMHDR.
                -16 | -7 | -8 | -754 | -753 => Seen(code, 0, 0, None),
                // DTN_DATETIMECHANGE (#626): dwFlags and the date and time.
                -759 => {
                    let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMECHANGE, lparam);
                    let st = crate::win32::monthcal::read_st(self, view.at(5)).unwrap();
                    let flags = view.get32(self, 4);
                    Seen(code, flags as i32, i32::from(st[2]), (flags == 0).then(|| st_text(&st)))
                }
                // MCN_SELCHANGE, MCN_SELECT: the first and last day.
                -749 | -746 => {
                    let view = View::new(&self.memory, &crate::win32::monthcal::NMSELCHANGE, lparam);
                    let (a, b) = (crate::win32::monthcal::read_st(self, view.at(4)).unwrap(), crate::win32::monthcal::read_st(self, view.at(5)).unwrap());
                    Seen(code, 0, 0, Some(format!("{}..{}", st_text(&a), st_text(&b))))
                }
                // MCN_GETDAYSTATE: answered with day 5 of every month bold.
                -747 => {
                    let view = View::new(&self.memory, &crate::win32::monthcal::NMDAYSTATE, lparam);
                    let start = crate::win32::monthcal::read_st(self, view.at(4)).unwrap();
                    let (count, states) = (view.get32(self, 5), view.get32(self, 6));
                    assert_ne!(states, 0, "a buffer for the states");
                    for i in 0..count {
                        let _ = self.memory.write_u32(states + 4 * i, 1 << 4);
                    }
                    Seen(code, count as i32, 0, Some(st_text(&start)))
                }
                // DTN_FORMATQUERY: the callback field 60 wide.
                -742 | -755 => {
                    let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMEFORMATQUERY, lparam);
                    let at = view.get32(self, 4);
                    let format = crate::win32::nt6::read_text(self, at, code == -742);
                    let _ = self.memory.write_u32(view.at(5), 60);
                    Seen(code, 0, 0, Some(format))
                }
                // DTN_FORMAT: "<letters:year>".
                -743 | -756 => {
                    let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMEFORMAT, lparam);
                    let at = view.get32(self, 4);
                    let format = crate::win32::nt6::read_text(self, at, code == -743);
                    let st = crate::win32::monthcal::read_st(self, view.at(5)).unwrap();
                    let at = view.get32(self, 6);
                    assert_eq!(at, view.at(7), "pszDisplay: szDisplay");
                    crate::win32::nt6::write_text(self, at, &format!("<{format}:{}>", st[0]), code == -743);
                    Seen(code, 0, 0, Some(format))
                }
                // DTN_WMKEYDOWN: the year one on.
                -744 | -757 => {
                    let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMEWMKEYDOWN, lparam);
                    let at = view.get32(self, 5);
                    let format = crate::win32::nt6::read_text(self, at, code == -744);
                    let mut st = crate::win32::monthcal::read_st(self, view.at(6)).unwrap();
                    st[0] += 1;
                    crate::win32::monthcal::write_st(self, view.at(6), &st);
                    Seen(code, view.get32(self, 4) as i32, 0, Some(format))
                }
                // DTN_USERSTRING: "next year" is the year one on, "none"
                // no date; else nothing taken.
                -745 | -758 => {
                    let view = View::new(&self.memory, &crate::win32::datetime::NMDATETIMESTRING, lparam);
                    let at = view.get32(self, 4);
                    let typed = crate::win32::nt6::read_text(self, at, code == -745);
                    let mut st = crate::win32::monthcal::read_st(self, view.at(5)).unwrap();
                    match typed.as_str() {
                        "next year" => {
                            st[0] += 1;
                            crate::win32::monthcal::write_st(self, view.at(5), &st);
                        }
                        "none" => view.set(self, 6, 1),
                        _ => view.set(self, 6, u32::MAX),
                    }
                    Seen(code, 0, 0, Some(typed))
                }
                -105 | -106 | -175 | -176 => {
                    let item = NMHDR.size(x64) + lparam;
                    let lvitem = View::new(&self.memory, &LVITEM, item);
                    let text = lvitem.get32(self, 5);
                    let wide = code < -150;
                    let text = (text != 0).then(|| crate::win32::nt6::read_text(self, text, wide));
                    Seen(code, lvitem.get32(self, 1) as i32, lvitem.get32(self, 8) as i32, text)
                }
                // LVN_BEGINDRAG, LVN_BEGINRDRAG, NM_RCLICK: ptAction too
                // (#741).
                -109 | -111 | -5 => {
                    let view = View::new(&self.memory, &NMLISTVIEW, lparam);
                    let at = format!("{} {}", view.get32(self, 9) as i32, view.get32(self, 10) as i32);
                    Seen(code, view.get32(self, 4) as i32, view.get32(self, 5) as i32, Some(at))
                }
                // LVN_ITEMCHANGED: uNewState and uOldState too;
                // LVN_ODSTATECHANGED (NMLVODSTATECHANGE, laid out as
                // NMLISTVIEW's first fields): iFrom, iTo and the states
                // (#765).
                -101 | -115 => {
                    let view = View::new(&self.memory, &NMLISTVIEW, lparam);
                    let states = format!("{:x} {:x}", view.get32(self, 6), view.get32(self, 7));
                    Seen(code, view.get32(self, 4) as i32, view.get32(self, 5) as i32, Some(states))
                }
                _ => {
                    let view = View::new(&self.memory, &NMLISTVIEW, lparam);
                    Seen(code, view.get32(self, 4) as i32, view.get32(self, 5) as i32, None)
                }
            };
            self.seen.push(seen);
            Some(self.answers.get(&code).copied().unwrap_or(0))
        }
    }

    /// A SYSTEMTIME's date as yyyy-mm-dd.
    fn st_text(st: &crate::win32::monthcal::St) -> String {
        format!("{:04}-{:02}-{:02}", st[0], st[1], st[3])
    }

    /// A context whose OTW procedures are reachable, with the program's
    /// top-level window, and a list in it (`style` and LVS_REPORT's view).
    fn program_list(ptr_size: u32, style: u32) -> (ApiContext, Program, u32) {
        let ctx = ApiContext {
            builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
        ctx.shared.borrow_mut().gui.active_hwnd = PARENT;
        let mut program = Program::new(ptr_size);
        let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | style, parent: PARENT, width: 300, height: 200, ..Default::default() };
        let list = user::create_window(&ctx, &mut program, params);
        assert_ne!(list, 0);
        (ctx, program, list)
    }

    /// LVM_INSERTCOLUMNW and LVM_INSERTITEMW, in the program's layout.
    fn fill(ctx: &ApiContext, program: &mut Program, list: u32, columns: &[(&str, i32)], items: &[&str]) {
        use crate::win32::nt6::testing::wide;
        for (index, (title, width)) in columns.iter().enumerate() {
            let text = 0x6_0000 + 0x100 * index as u32;
            program.write_bytes(text, &wide(title)).unwrap();
            let column = 0x5_0000;
            let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVCOLUMN, column);
            for (field, value) in [(0, 0x7), (1, 0), (2, *width as u32), (3, text)] {
                view.set(program, field, value);
            }
            assert_eq!(listview_proc(ctx, program, list, 0x1061, index as u32, column), index as u32);
        }
        for (index, label) in items.iter().enumerate() {
            let text = 0x6_8000 + 0x100 * index as u32;
            program.write_bytes(text, &wide(label)).unwrap();
            let item = 0x5_1000;
            let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, 1 | 4), (1, index as u32), (5, text), (8, 0x50 + index as u32)] {
                view.set(program, field, value);
            }
            assert_eq!(listview_proc(ctx, program, list, 0x104D, 0, item), index as u32);
        }
    }

    fn send(ctx: &ApiContext, program: &mut Program, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        user::send(ctx, program, hwnd, msg, wparam, lparam)
    }

    fn at(x: i32, y: i32) -> u32 {
        (x as u32 & 0xFFFF) | (y as u32) << 16
    }

    const HDN_ITEMCHANGING: i32 = -300;
    const HDN_ITEMCHANGED: i32 = -301;
    const HDN_ITEMCLICK: i32 = -302;
    const HDN_DIVIDERDBLCLICK: i32 = -305;
    const HDN_BEGINTRACK: i32 = -306;
    const HDN_ENDTRACK: i32 = -307;
    const HDN_TRACK: i32 = -308;

    /// #534: a report view makes a SysHeader32 child at its top
    /// (LVM_GETHEADER), its columns the header's items (HDM_GETITEMCOUNT,
    /// HDM_GETITEMRECT, HDM_GETITEM, HDM_LAYOUT, HDM_HITTEST), in both
    /// layouts.
    #[test]
    fn a_report_view_has_a_header_control_with_its_columns() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            let header = listview_proc(&ctx, &mut program, list, 0x101F, 0, 0);
            assert_ne!(header, 0, "LVM_GETHEADER");
            let window = ctx.shared.borrow().gui.window(header).cloned().unwrap();
            assert_eq!((window.class.as_str(), window.parent), ("SysHeader32", list));
            assert_eq!(window.style & crate::win32::header::HDS_BUTTONS, crate::win32::header::HDS_BUTTONS);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One", "Two"]);
            assert_eq!(send(&ctx, &mut program, header, 0x1200, 0, 0), 2, "HDM_GETITEMCOUNT");
            let height = ListFont::of(&ctx, list).header_height();
            let rect = 0x7_0000;
            assert_eq!(send(&ctx, &mut program, header, 0x1207, 1, rect), 1);
            assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(crate::win32::gfx::Rect::new(100, 0, 160, height)), "HDM_GETITEMRECT");
            // HDM_GETITEMW: the title and width.
            let item = 0x7_1000;
            let hditem = crate::win32::x64::View::new(&program, &crate::win32::header::HDITEM, item);
            for (field, value) in [(0, 0x3), (2, 0x7_2000), (4, 32)] {
                hditem.set(&mut program, field, value);
            }
            assert_eq!(send(&ctx, &mut program, header, 0x120B, 1, item), 1);
            assert_eq!((crate::win32::nt6::read_text(&mut program, 0x7_2000, true).as_str(), hditem.get32(&mut program, 1)), ("Size", 60));
            // HDM_LAYOUT: the header at the rectangle's top, as high as
            // its font's; the rectangle under it.
            let (layout, pos) = (0x7_3000, 0x7_3100);
            let _ = crate::win32::gdi::write_rect(&mut program, rect, crate::win32::gfx::Rect::new(0, 0, 300, 200));
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::CBT_CREATEWND, layout);
            view.set(&mut program, 0, rect);
            view.set(&mut program, 1, pos);
            assert_eq!(send(&ctx, &mut program, header, 0x1205, 0, layout), 1);
            let wp = crate::win32::x64::View::new(&program, &crate::win32::x64::WINDOWPOS, pos);
            assert_eq!((wp.get32(&mut program, 0), wp.get32(&mut program, 4), wp.get32(&mut program, 5)), (header, 300, height as u32));
            assert_eq!(crate::win32::gdi::read_rect(&mut program, rect).map(|r| r.top), Some(height));
            // HDM_HITTEST: on the second title, on the first's divider.
            for (x, flags, item) in [(130, crate::win32::header::HHT_ONHEADER, 1), (98, crate::win32::header::HHT_ONDIVIDER, 0)] {
                let _ = program.write_u32(rect, x);
                let _ = program.write_u32(rect + 4, 5);
                assert_eq!(send(&ctx, &mut program, header, 0x1206, 0, rect), item, "HDM_HITTEST at {x}");
                assert_eq!(program.read_u32(rect + 8), Some(flags));
            }
            // The header covers the list's top: as wide as the list, its
            // font's height, shown.
            let w = ctx.shared.borrow().gui.window(header).cloned().unwrap();
            assert_eq!((w.x, w.y, w.width, w.height, w.visible), (0, 0, 300, height, true));
            // LVM_GETCOLUMNWIDTH from the header's.
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 1, 0), 60);
        }
    }

    /// #534: a click on a column's title is LVN_COLUMNCLICK (iItem -1,
    /// iSubItem the column), then the header's HDN_ITEMCLICK handed on,
    /// in the parent's character set (ANSI here), in both layouts; a
    /// press let go elsewhere clicks nothing; the mouse let go is
    /// NM_RELEASEDCAPTURE; LVS_NOSORTHEADER titles are no buttons.
    #[test]
    fn a_click_on_a_title_is_a_column_click() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
            let header = header_of(&ctx, list);
            program.take();
            send(&ctx, &mut program, header, 0x0201, 0, at(130, 5));
            assert_eq!(ctx.shared.borrow().gui.capture, header, "the header captures the mouse");
            send(&ctx, &mut program, header, 0x0202, 0, at(131, 6));
            assert_eq!(program.take(), vec![Seen(LVN_COLUMNCLICK as i32, -1, 1, None), Seen(HDN_ITEMCLICK, 1, -1, None), Seen(-16, 0, 0, None)], "{ptr_size}");
            assert_eq!(ctx.shared.borrow().gui.capture, 0);
            send(&ctx, &mut program, header, 0x0201, 0, at(130, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(30, 5));
            assert_eq!(program.take(), vec![Seen(-16, 0, 0, None)], "let go on another title");
            // The header's own parent (the list) hears, after
            // HDN_ITEMCLICK, NM_RELEASEDCAPTURE: WinForms raises
            // ColumnClick there. (Its character set stays the one it
            // was made with: Unicode for a list.)
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().parent = PARENT;
            send(&ctx, &mut program, header, 0x0201, 0, at(130, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(130, 5));
            assert_eq!(program.take(), vec![Seen(HDN_ITEMCLICK, 1, -1, None), Seen(-16, 0, 0, None)], "{ptr_size}");
        }
        let (ctx, mut program, list) = program_list(4, LVS_REPORT | LVS_NOSORTHEADER);
        fill(&ctx, &mut program, list, &[("Name", 100)], &[]);
        let header = header_of(&ctx, list);
        program.take();
        send(&ctx, &mut program, header, 0x0201, 0, at(30, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(30, 5));
        assert_eq!(program.take(), vec![]);
    }

    /// #534: dragging a divider resizes its column as it goes
    /// (HDS_FULLDRAG): HDN_BEGINTRACK, then each move HDN_TRACK,
    /// HDN_ITEMCHANGING and HDN_ITEMCHANGED with the new width, and when
    /// let go HDN_ENDTRACK and the width set again (what WinForms takes);
    /// the list's column follows. HDN_TRACK answered TRUE ends the drag. A parent refusing the change
    /// (HDN_ITEMCHANGING TRUE) keeps the width; refusing HDN_BEGINTRACK
    /// keeps the divider still. LVM_SETCOLUMNWIDTH goes through the
    /// header too, and a double click on a divider autosizes the column.
    /// The list keeps HDN_BEGINTRACK to itself (#636): its parent hears
    /// the rest.
    #[test]
    fn dragging_a_divider_resizes_its_column() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
            let header = header_of(&ctx, list);
            program.take();
            send(&ctx, &mut program, header, 0x0201, 0, at(98, 5));
            send(&ctx, &mut program, header, 0x0200, 1, at(128, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(128, 5));
            assert_eq!(
                program.take(),
                vec![
                    Seen(HDN_TRACK, 0, 130, None),
                    Seen(HDN_ITEMCHANGING, 0, 130, None),
                    Seen(HDN_ITEMCHANGED, 0, 130, None),
                    Seen(HDN_ENDTRACK, 0, 130, None),
                    Seen(HDN_ITEMCHANGING, 0, 130, None),
                    Seen(HDN_ITEMCHANGED, 0, 130, None),
                    Seen(-16, 0, 0, None)
                ],
                "{ptr_size}"
            );
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 130, "the list's column");
            // HDN_TRACK answered TRUE ends the drag there: no change.
            program.answers.insert(HDN_TRACK, 1);
            send(&ctx, &mut program, header, 0x0201, 0, at(128, 5));
            send(&ctx, &mut program, header, 0x0200, 1, at(140, 5));
            assert_eq!(ctx.shared.borrow().gui.capture, 0, "the drag ended");
            send(&ctx, &mut program, header, 0x0202, 0, at(140, 5));
            assert_eq!(program.take(), vec![Seen(HDN_TRACK, 0, 142, None), Seen(HDN_ENDTRACK, 0, 142, None)]);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 130);
            program.answers.clear();
            let rect = 0x7_0000;
            send(&ctx, &mut program, header, 0x1207, 1, rect);
            assert_eq!(program.read_u32(rect), Some(130), "the next title moved");
            // Refused: the width stays.
            program.answers.insert(HDN_ITEMCHANGING, 1);
            send(&ctx, &mut program, header, 0x0201, 0, at(128, 5));
            send(&ctx, &mut program, header, 0x0200, 1, at(150, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(150, 5));
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 130);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, 1, 70), 0, "LVM_SETCOLUMNWIDTH refused too");
            program.answers.clear();
            program.take();
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, 1, 70), 1);
            assert_eq!(program.take(), vec![Seen(HDN_ITEMCHANGING, 1, 70, None), Seen(HDN_ITEMCHANGED, 1, 70, None)], "LVM_SETCOLUMNWIDTH");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 1, 0), 70);
            // No tracking when HDN_BEGINTRACK is refused: the header's
            // own parent's (a list's parent is not asked, #636).
            program.answers.insert(HDN_BEGINTRACK, 1);
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().parent = PARENT;
            send(&ctx, &mut program, header, 0x0201, 0, at(128, 5));
            send(&ctx, &mut program, header, 0x0200, 1, at(160, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(160, 5));
            assert_eq!(program.take(), vec![Seen(HDN_BEGINTRACK, 0, 130, None)]);
            assert_eq!(crate::win32::header::with_header(&ctx, header, |hd| hd.items[0].width), 130);
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().parent = list;
            // A double click on the divider: the column fits its texts.
            program.answers.clear();
            send(&ctx, &mut program, header, 0x0203, 0, at(128, 5));
            let fitted = user::text_width(b"One") + TRAILING_ITEM_PADDING;
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0) as i32, fitted);
            assert_eq!(program.take(), vec![Seen(HDN_ITEMCHANGING, 0, fitted, None), Seen(HDN_ITEMCHANGED, 0, fitted, None), Seen(HDN_DIVIDERDBLCLICK, 0, -1, None)]);
        }
    }

    /// #534: a program changing a title through the header
    /// (HDM_SETITEM, as sort arrows are set) changes the list's column;
    /// LVM_SETCOLUMN and LVM_DELETECOLUMN change the header's; the
    /// columns' widths are the header's.
    #[test]
    fn the_header_and_the_columns_stay_one() {
        use crate::win32::nt6::testing::wide;
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
        let header = header_of(&ctx, list);
        let item = 0x7_1000;
        program.write_bytes(0x7_2000, &wide("Bytes")).unwrap();
        let hditem = crate::win32::x64::View::new(&program, &crate::win32::header::HDITEM, item);
        for (field, value) in [(0, 0x2 | 0x4), (2, 0x7_2000), (5, crate::win32::header::HDF_STRING | crate::win32::header::HDF_SORTUP)] {
            hditem.set(&mut program, field, value);
        }
        assert_eq!(send(&ctx, &mut program, header, 0x120C, 1, item), 1, "HDM_SETITEMW");
        assert_eq!(with_list(&ctx, list, |l| l.columns[1].0.clone()), &units("Bytes")[..]);
        assert_eq!(crate::win32::header::with_header(&ctx, header, |h| h.items[1].fmt) & crate::win32::header::HDF_SORTUP, crate::win32::header::HDF_SORTUP);
        // LVM_SETCOLUMNW: the header's title.
        program.write_bytes(0x7_2100, &wide("Größe")).unwrap();
        let column = 0x5_0000;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
        for (field, value) in [(0, 0x4), (3, 0x7_2100)] {
            view.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1060, 1, column), 1);
        assert_eq!(crate::win32::header::with_header(&ctx, header, |h| h.items[1].text.clone()), with_list(&ctx, list, |l| l.columns[1].0.clone()));
        // LVM_GETCOLUMNWIDTH asks the header, as Windows does: a width the
        // header has before the list hears of it (WinForms reads it while
        // HDN_ITEMCHANGED is on its way to the list).
        crate::win32::header::with_header(&ctx, header, |h| h.items[0].width = 77);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 77);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101C, 0, 0), 1, "LVM_DELETECOLUMN");
        assert_eq!(send(&ctx, &mut program, header, 0x1200, 0, 0), 1);
    }

    /// A list in an icon view makes no header until it is asked for one
    /// in report view; LVS_NOCOLUMNHEADER keeps it hidden.
    #[test]
    fn a_header_only_shows_in_report_view() {
        let (ctx, mut program, list) = program_list(4, LVS_ICON);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101F, 0, 0), 0);
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_REPORT, 0);
        let header = header_of(&ctx, list);
        assert_ne!(header, 0, "LVM_SETVIEW to report view makes it");
        assert!(ctx.shared.borrow().gui.window(header).unwrap().visible);
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_LIST, 0);
        assert!(!ctx.shared.borrow().gui.window(header).unwrap().visible, "hidden in list view");
        let (ctx, mut program, list) = program_list(4, LVS_REPORT | LVS_NOCOLUMNHEADER);
        let header = listview_proc(&ctx, &mut program, list, 0x101F, 0, 0);
        assert!(header != 0 && !ctx.shared.borrow().gui.window(header).unwrap().visible);
    }

    /// The text an item's label has now.
    fn label(ctx: &ApiContext, program: &mut Program, list: u32, index: usize) -> String {
        String::from_utf16(&display_text(ctx, program, list, index, 0)).unwrap()
    }

    fn type_into(ctx: &ApiContext, edit: u32, text: &str) {
        ctx.shared.borrow_mut().gui.window_mut(edit).unwrap().text = text.as_bytes().to_vec();
    }

    const BEGIN: i32 = -105;
    const END: i32 = -106;

    /// #532: LVM_EDITLABEL opens an Edit control over the item's label
    /// with its text, in the list's font, and tells the parent
    /// (LVN_BEGINLABELEDIT: the item, its lParam and text); LVM_GETEDITCONTROL
    /// gives it. Enter ends it: LVN_ENDLABELEDIT with the typed text, which
    /// the item takes only when the parent answers TRUE; the edit goes and
    /// the list has the focus again. In both layouts.
    #[test]
    fn enter_ends_a_label_edit_with_its_text() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_EDITLABELS);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
            program.take();
            let edit = listview_proc(&ctx, &mut program, list, 0x1076, 1, 0);
            assert_ne!(edit, 0, "LVM_EDITLABELW");
            assert_eq!(program.take(), vec![Seen(BEGIN, 1, 0x51, Some("Two".into()))], "{ptr_size}");
            let window = ctx.shared.borrow().gui.window(edit).cloned().unwrap();
            assert_eq!((window.class.as_str(), window.parent, window.text.as_slice(), window.visible), ("Edit", list, &b"Two"[..], true));
            assert_eq!(window.wndproc, 0x7000_030C, "comctl32's label edit procedure");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1018, 0, 0), edit, "LVM_GETEDITCONTROL");
            assert_eq!(ctx.shared.borrow().gui.focus_hwnd, edit);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x102C, 1, LVIS_SELECTED | LVIS_FOCUSED), LVIS_SELECTED | LVIS_FOCUSED, "the item is selected");
            let label = item_rects(&ctx, &mut program, list, 1).unwrap().label;
            assert_eq!((window.x, window.y), (label.left, label.top - 1), "over its label");
            assert_eq!(send(&ctx, &mut program, edit, 0x0087, VK_RETURN, 0), 0x5, "it wants Enter and Escape");
            type_into(&ctx, edit, "Zwei");
            send(&ctx, &mut program, edit, 0x0100, VK_RETURN, 0);
            assert_eq!(program.take(), vec![Seen(END, 1, 0x51, Some("Zwei".into()))]);
            assert!(ctx.shared.borrow().gui.window(edit).is_none(), "the edit is gone");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1018, 0, 0), 0);
            assert_eq!(ctx.shared.borrow().gui.focus_hwnd, list);
            assert_eq!(super::tests::label(&ctx, &mut program, list, 1), "Two", "the parent answered FALSE");
            program.answers.insert(END, 1);
            let edit = listview_proc(&ctx, &mut program, list, 0x1076, 1, 0);
            type_into(&ctx, edit, "Zwei");
            send(&ctx, &mut program, edit, 0x0100, VK_RETURN, 0);
            assert_eq!(super::tests::label(&ctx, &mut program, list, 1), "Zwei", "TRUE: the item takes it");
        }
    }

    /// #532: Escape, LVM_CANCELEDITLABEL and an unchanged text end an edit
    /// with no text (a NULL pszText), the item keeping its own; losing
    /// the focus ends it with its text; a parent refusing
    /// LVN_BEGINLABELEDIT (TRUE) leaves no edit; LVM_EDITLABEL past the
    /// items opens none.
    #[test]
    fn escape_and_the_focus_end_a_label_edit() {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT | LVS_EDITLABELS);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
        program.answers.insert(END, 1);
        program.take();
        let edit = listview_proc(&ctx, &mut program, list, 0x1076, 0, 0);
        type_into(&ctx, edit, "Uno");
        send(&ctx, &mut program, edit, 0x0100, VK_ESCAPE, 0);
        assert_eq!(program.take(), vec![Seen(BEGIN, 0, 0x50, Some("One".into())), Seen(END, 0, 0x50, None)]);
        assert_eq!(super::tests::label(&ctx, &mut program, list, 0), "One");
        let edit = listview_proc(&ctx, &mut program, list, 0x1076, 0, 0);
        type_into(&ctx, edit, "Uno");
        listview_proc(&ctx, &mut program, list, 0x10B3, 0, 0);
        assert_eq!(program.take()[1], Seen(END, 0, 0x50, None), "LVM_CANCELEDITLABEL");
        assert!(ctx.shared.borrow().gui.window(edit).is_none());
        let edit = listview_proc(&ctx, &mut program, list, 0x1076, 0, 0);
        send(&ctx, &mut program, edit, 0x0100, VK_RETURN, 0);
        assert_eq!(program.take()[1], Seen(END, 0, 0x50, None), "the same text");
        // The focus elsewhere (the program's window): its text is kept.
        let edit = listview_proc(&ctx, &mut program, list, 0x1076, 0, 0);
        type_into(&ctx, edit, "Uno");
        user::set_focus(&ctx, &mut program, PARENT);
        assert_eq!(program.take()[1], Seen(END, 0, 0x50, Some("Uno".into())));
        assert!(ctx.shared.borrow().gui.window(edit).is_none());
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, PARENT, "the focus stays where it went");
        assert_eq!(super::tests::label(&ctx, &mut program, list, 0), "Uno");
        // In a dialog's message loop (IsDialogMessage) Escape is the
        // edit's (DLGC_WANTALLKEYS), not the window's IDCANCEL.
        let edit = listview_proc(&ctx, &mut program, list, 0x1076, 1, 0);
        program.take();
        program.commands.clear();
        let msg = 0x7_8000;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::MSG, msg);
        for (field, value) in [(0, edit), (1, 0x0100), (2, VK_ESCAPE), (3, 0x0001_0001)] {
            view.set(&mut program, field, value);
        }
        let import = crate::kernel::pe::ImportName::ByName("IsDialogMessageA".into());
        let handled = crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", &import, &[PARENT, msg], 0).map(|o| o.value);
        assert_eq!(handled, Some(1));
        assert!(program.commands.is_empty(), "no IDCANCEL: {:?}", program.commands);
        assert_eq!(program.take(), vec![Seen(END, 1, 0x51, None)]);
        assert!(ctx.shared.borrow().gui.window(edit).is_none());
        // Refused.
        program.answers.insert(BEGIN, 1);
        let before = ctx.shared.borrow().gui.windows.len();
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1076, 1, 0), 0);
        assert_eq!(ctx.shared.borrow().gui.windows.len(), before, "no edit left");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1018, 0, 0), 0);
        program.answers.clear();
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1076, 7, 0), 0, "no such item");
    }

    /// #532: in an LVS_EDITLABELS list with the focus, F2 edits the
    /// focused item, and a second click on a selected item's label edits
    /// it once the double-click time has passed (WM_TIMER) unless a double
    /// click came or the button was let go off the label; without
    /// LVS_EDITLABELS neither does.
    #[test]
    fn f2_and_a_slow_second_click_edit_a_label() {
        for style in [LVS_REPORT | LVS_EDITLABELS, LVS_REPORT] {
            let editable = style & LVS_EDITLABELS != 0;
            let (ctx, mut program, list) = program_list(4, style);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
            let second = item_rects(&ctx, &mut program, list, 1).unwrap().text;
            let on_label = at(second.left + 3, second.top + 3);
            // The first click selects and focuses; nothing to edit yet.
            send(&ctx, &mut program, list, 0x0201, 1, on_label);
            send(&ctx, &mut program, list, 0x0202, 0, on_label);
            let timer = |ctx: &ApiContext| ctx.shared.borrow().gui.timers.iter().any(|t| t.hwnd == list && t.id == u64::from(EDIT_TIMER));
            assert!(!timer(&ctx));
            // The second: the timer, then the edit.
            send(&ctx, &mut program, list, 0x0201, 1, on_label);
            send(&ctx, &mut program, list, 0x0202, 0, on_label);
            assert_eq!(timer(&ctx), editable);
            send(&ctx, &mut program, list, 0x0113, EDIT_TIMER, 0);
            assert!(!timer(&ctx));
            let edit = listview_proc(&ctx, &mut program, list, 0x1018, 0, 0);
            assert_eq!(edit != 0, editable, "{style:#x}");
            if editable {
                send(&ctx, &mut program, edit, 0x0100, VK_ESCAPE, 0);
            }
            // A double click edits nothing.
            send(&ctx, &mut program, list, 0x0201, 1, on_label);
            send(&ctx, &mut program, list, 0x0202, 0, on_label);
            send(&ctx, &mut program, list, 0x0203, 1, on_label);
            send(&ctx, &mut program, list, 0x0202, 0, on_label);
            assert!(!timer(&ctx), "the double click stopped it");
            send(&ctx, &mut program, list, 0x0113, EDIT_TIMER, 0);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1018, 0, 0), 0);
            // Let go off the label: no edit.
            send(&ctx, &mut program, list, 0x0201, 1, on_label);
            assert_eq!(timer(&ctx), editable);
            send(&ctx, &mut program, list, 0x0202, 0, at(second.right + 20, second.top + 3));
            assert!(!timer(&ctx));
            // WinForms keeps WM_LBUTTONUP from the list (Windows' list
            // takes it in WM_LBUTTONDOWN's loop): the press alone is the
            // second click.
            send(&ctx, &mut program, list, 0x0201, 1, on_label);
            send(&ctx, &mut program, list, 0x0113, EDIT_TIMER, 0);
            let edit = listview_proc(&ctx, &mut program, list, 0x1018, 0, 0);
            assert_eq!(edit != 0, editable);
            if editable {
                send(&ctx, &mut program, edit, 0x0100, VK_ESCAPE, 0);
            }
            // F2.
            send(&ctx, &mut program, list, 0x0100, VK_F2, 0);
            let edit = listview_proc(&ctx, &mut program, list, 0x1018, 0, 0);
            assert_eq!(edit != 0, editable);
            if editable {
                assert_eq!(ctx.shared.borrow().gui.window(edit).unwrap().text, b"Two");
            }
        }
    }

    /// The selected items, and the focused one.
    fn selection(ctx: &ApiContext, program: &mut Program, list: u32) -> (Vec<usize>, Option<usize>) {
        let count = listview_proc(ctx, program, list, 0x1004, 0, 0) as usize;
        let selected = (0..count).filter(|&i| listview_proc(ctx, program, list, 0x102C, i as u32, LVIS_SELECTED) != 0).collect();
        let focused = listview_proc(ctx, program, list, 0x100C, u32::MAX, 1);
        (selected, (focused != u32::MAX).then_some(focused as usize))
    }

    /// LVM_SETITEMSTATE(index, LVITEM with state and stateMask).
    fn set_item_state(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, state: u32, mask: u32) -> u32 {
        let item = 0x5_8000;
        let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
        view.set(program, 3, state);
        view.set(program, 4, mask);
        listview_proc(ctx, program, list, 0x102B, index, item)
    }

    /// The items LVN_ITEMCHANGED told the parent of, and forget them.
    fn changed(program: &mut Program) -> Vec<i32> {
        let seen = core::mem::take(&mut program.seen);
        seen.iter().filter(|s| s.0 == LVN_ITEMCHANGED as i32).map(|s| s.1).collect()
    }

    /// #744: LVM_SETITEMSTATE changes the item it names: selecting one
    /// adds it to the selection (LVS_SINGLESEL keeps one), focusing one
    /// takes the focus from the other; every item (-1) may be selected
    /// but not focused. The first item focused is the selection mark.
    #[test]
    fn setitemstate_adds_to_the_selection_but_in_a_single_selection_list() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d"]);
            changed(&mut program);
            assert_eq!(set_item_state(&ctx, &mut program, list, 0, LVIS_SELECTED, LVIS_SELECTED), 1);
            assert_eq!(set_item_state(&ctx, &mut program, list, 2, LVIS_SELECTED, LVIS_SELECTED), 1);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 2, "LVM_GETSELECTEDCOUNT");
            assert_eq!(selection(&ctx, &mut program, list), (vec![0, 2], None));
            assert_eq!(changed(&mut program), vec![0, 2], "one LVN_ITEMCHANGED each");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), u32::MAX, "no selection mark yet");
            set_item_state(&ctx, &mut program, list, 1, LVIS_FOCUSED, LVIS_FOCUSED);
            set_item_state(&ctx, &mut program, list, 3, LVIS_FOCUSED | LVIS_SELECTED, LVIS_FOCUSED | LVIS_SELECTED);
            assert_eq!(selection(&ctx, &mut program, list), (vec![0, 2, 3], Some(3)), "one focus");
            assert_eq!(changed(&mut program), vec![1, 1, 3], "item 1 focused, then not");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 1, "the first item focused");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1043, 0, 2), 1, "LVM_SETSELECTIONMARK: the old one");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1043, 0, 9), 2, "past the items: kept");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 2);
            // Deselecting one leaves the others.
            set_item_state(&ctx, &mut program, list, 0, 0, LVIS_SELECTED);
            assert_eq!(selection(&ctx, &mut program, list).0, vec![2, 3]);
            // Every item: selected; focused, refused.
            assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_SELECTED, LVIS_SELECTED), 1);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 4);
            assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_FOCUSED, LVIS_FOCUSED), 0);
            assert_eq!(selection(&ctx, &mut program, list).1, Some(3));
            // The mark follows its item when one is deleted before it.
            listview_proc(&ctx, &mut program, list, 0x1008, 0, 0);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 1);

            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SINGLESEL);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d"]);
            set_item_state(&ctx, &mut program, list, 0, LVIS_SELECTED, LVIS_SELECTED);
            changed(&mut program);
            set_item_state(&ctx, &mut program, list, 2, LVIS_SELECTED, LVIS_SELECTED);
            assert_eq!(selection(&ctx, &mut program, list).0, vec![2], "LVS_SINGLESEL keeps one");
            assert_eq!(changed(&mut program), vec![0, 2]);
            assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_SELECTED, LVIS_SELECTED), 0, "not all of them");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 1);
        }
    }

    /// A press of the left button on item `index`'s label with `keys`
    /// (MK_CONTROL, MK_SHIFT).
    fn press(ctx: &ApiContext, program: &mut Program, list: u32, index: usize, keys: u32) {
        let label = item_rects(ctx, program, list, index).unwrap().text;
        send(ctx, program, list, 0x0201, 1 | keys, at(label.left + 3, label.top + 3));
    }

    /// #743: Ctrl+click toggles an item, Shift+click selects the range
    /// from the selection mark, both add it; a plain click selects one
    /// item, and on one of several selected items (its button let go
    /// without a drag) it ends with that one alone; a click on no item
    /// deselects all. An LVS_SINGLESEL list keeps one.
    #[test]
    fn ctrl_and_shift_clicks_select_several_items() {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d", "e"]);
        program.take();
        press(&ctx, &mut program, list, 1, 0);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)));
        assert_eq!(program.take(), vec![Seen(NM_CLICK as i32, 1, 0, None)]);
        press(&ctx, &mut program, list, 3, MK_CONTROL);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 3], Some(3)));
        press(&ctx, &mut program, list, 1, MK_CONTROL);
        assert_eq!(selection(&ctx, &mut program, list), (vec![3], Some(1)), "Ctrl toggles it off; the focus moves");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 1, "the mark");
        press(&ctx, &mut program, list, 4, MK_SHIFT);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 3, 4], Some(4)), "from the mark");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 1, "the mark stays");
        press(&ctx, &mut program, list, 0, MK_SHIFT);
        assert_eq!(selection(&ctx, &mut program, list).0, vec![0, 1], "the range again: the rest deselected");
        press(&ctx, &mut program, list, 3, MK_CONTROL);
        press(&ctx, &mut program, list, 4, MK_CONTROL | MK_SHIFT);
        assert_eq!(selection(&ctx, &mut program, list), (vec![0, 1, 3, 4], Some(4)), "Ctrl+Shift adds the range");
        program.take();
        // A click (let go at once) on one of them: it alone.
        press(&ctx, &mut program, list, 1, 0);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)));
        // On no item: none.
        send(&ctx, &mut program, list, 0x0201, 1, at(50, 190));
        assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new());
        assert_eq!(program.take(), vec![Seen(NM_CLICK as i32, 1, 0, None), Seen(NM_CLICK as i32, -1, 0, None)]);

        // The icon views alike.
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_SMALLICON, 0);
        for (index, keys) in [(0, 0), (2, MK_CONTROL)] {
            let rect = item_rects(&ctx, &mut program, list, index).unwrap().text;
            send(&ctx, &mut program, list, 0x0201, 1 | keys, at(rect.left + 2, rect.top + 2));
        }
        assert_eq!(selection(&ctx, &mut program, list), (vec![0, 2], Some(2)));

        let (ctx, mut program, list) = program_list(4, LVS_REPORT | LVS_SINGLESEL);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c"]);
        press(&ctx, &mut program, list, 0, 0);
        press(&ctx, &mut program, list, 2, MK_CONTROL);
        press(&ctx, &mut program, list, 1, MK_SHIFT);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)), "LVS_SINGLESEL: one");
    }

    /// #743: the keys move the focus: an arrow selects the item alone,
    /// Shift+arrow the range from the mark, Ctrl+arrow only moves the
    /// focus and Ctrl+Space toggles the focused item; Space selects it.
    #[test]
    fn shift_and_ctrl_with_the_keys_select_several_items() {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d", "e"]);
        let key = |ctx: &ApiContext, program: &mut Program, vk: u32, shift: bool, ctrl: bool| {
            ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
            ctx.shared.borrow_mut().gui.keys[0x11] = if ctrl { 0x80 } else { 0 };
            send(ctx, program, list, 0x0100, vk, 0);
        };
        const DOWN: u32 = 0x28;
        const UP: u32 = 0x26;
        const SPACE: u32 = 0x20;
        key(&ctx, &mut program, DOWN, false, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![0], Some(0)));
        key(&ctx, &mut program, DOWN, false, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)));
        key(&ctx, &mut program, DOWN, true, false);
        key(&ctx, &mut program, DOWN, true, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 3], Some(3)), "Shift: from the mark");
        key(&ctx, &mut program, UP, true, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2], Some(2)));
        key(&ctx, &mut program, DOWN, false, true);
        key(&ctx, &mut program, DOWN, false, true);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2], Some(4)), "Ctrl moves the focus alone");
        key(&ctx, &mut program, SPACE, false, true);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 4], Some(4)), "Ctrl+Space adds it");
        key(&ctx, &mut program, SPACE, false, true);
        assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2], "and takes it out");
        key(&ctx, &mut program, SPACE, false, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![4], Some(4)), "Space: it alone");
    }

    /// #741: a press on an item that moves past the drag rectangle
    /// (SM_CXDRAG x SM_CYDRAG) with the button held is LVN_BEGINDRAG
    /// (iItem, ptAction where it was pressed), the selection kept and no
    /// NM_CLICK; one that stays in it is a click. The right button's:
    /// LVN_BEGINRDRAG, or NM_RCLICK and WM_CONTEXTMENU.
    #[test]
    fn dragging_an_item_is_lvn_begindrag() {
        use crate::win32::RawInput;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b", "c", "d"]);
            press(&ctx, &mut program, list, 1, 0);
            press(&ctx, &mut program, list, 3, MK_CONTROL);
            program.take();
            program.host = true;
            let label = item_rects(&ctx, &mut program, list, 1).unwrap().text;
            let (x, y) = (label.left + 3, label.top + 3);
            let (sx, sy) = {
                let shared = ctx.shared.borrow();
                let (cx, cy) = user::client_screen_origin(&shared.gui, list);
                (cx + x, cy + y)
            };
            let input = |ctx: &ApiContext, button: u8, events: &[RawInput]| {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.keys[1 + button as usize] = 0x80;
                for event in events {
                    shared.gui.push_input(*event);
                }
            };
            let up = |button| RawInput::Button { x: sx + 4, y: sy, button, down: false };
            // Pressed on a selected item, dragged: the selection stays.
            input(&ctx, 0, &[RawInput::Move { x: sx + 2, y: sy }, RawInput::Move { x: sx + 4, y: sy }, up(0)]);
            send(&ctx, &mut program, list, 0x0201, 1, at(x, y));
            assert_eq!(program.take(), vec![Seen(LVN_BEGINDRAG as i32, 1, 0, Some(format!("{x} {y}")))]);
            assert_eq!(selection(&ctx, &mut program, list), (vec![1, 3], Some(1)));
            assert_eq!(ctx.shared.borrow_mut().gui.input.drain(..).collect::<Vec<_>>(), vec![up(0)], "the release is the drag's");
            // Let go in the rectangle: a click; it alone.
            input(&ctx, 0, &[RawInput::Move { x: sx + 3, y: sy - 3 }, up(0)]);
            send(&ctx, &mut program, list, 0x0201, 1, at(x, y));
            assert_eq!(program.take(), vec![Seen(NM_CLICK as i32, 1, 0, None)]);
            assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)));
            // The right button, on another item: it is selected; dragged.
            let third = item_rects(&ctx, &mut program, list, 2).unwrap().text;
            let (tx, ty) = (third.left + 3, third.top + 3);
            input(&ctx, 1, &[RawInput::Move { x: sx, y: sy + (ty - y) + 6 }]);
            send(&ctx, &mut program, list, 0x0204, 2, at(tx, ty));
            assert_eq!(program.take(), vec![Seen(LVN_BEGINRDRAG as i32, 2, 0, Some(format!("{tx} {ty}")))]);
            assert_eq!(selection(&ctx, &mut program, list), (vec![2], Some(2)));
            // Let go: NM_RCLICK, then the context menu (the parent's).
            input(&ctx, 1, &[RawInput::Button { x: sx, y: sy + (ty - y), button: 1, down: false }]);
            send(&ctx, &mut program, list, 0x0204, 2, at(tx, ty));
            assert_eq!(program.take(), vec![Seen(crate::win32::header::NM_RCLICK as i32, 2, 0, Some(format!("{tx} {ty}")))]);
            assert_eq!(program.context_menus, vec![(list, (sx as u32 & 0xFFFF) | ((sy + ty - y) as u32) << 16)]);
            send(&ctx, &mut program, list, 0x0205, 0, at(tx, ty));
            assert_eq!(program.context_menus.len(), 1, "WM_RBUTTONUP is no second menu");
            assert_eq!(program.waits, 0, "never waited");
        }
    }

    /// A key pressed with Shift and Ctrl held or not.
    fn key(ctx: &ApiContext, program: &mut Program, list: u32, vk: u32, shift: bool, ctrl: bool) {
        ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
        ctx.shared.borrow_mut().gui.keys[0x11] = if ctrl { 0x80 } else { 0 };
        send(ctx, program, list, 0x0100, vk, 0);
        ctx.shared.borrow_mut().gui.keys[0x10] = 0;
        ctx.shared.borrow_mut().gui.keys[0x11] = 0;
    }

    /// The LVN_ITEMCHANGEDs (-101) and LVN_ODSTATECHANGEDs (-115) seen,
    /// with their item (iFrom), and forget all.
    fn state_changes(program: &mut Program) -> Vec<(i32, i32)> {
        core::mem::take(&mut program.seen).into_iter().filter(|s| s.0 == -101 || s.0 == -115).map(|s| (s.0, s.1)).collect()
    }

    /// #765: a virtual list's keys select as Windows' do (the sequences
    /// of Wine's test_ownerdata_multiselect, which Windows passes): the
    /// selection goes whole in one LVN_ITEMCHANGED of row -1, a range of
    /// more than one row is one LVN_ODSTATECHANGED, one row an
    /// LVN_ITEMCHANGED; the focus moves item by item.
    #[test]
    fn a_virtual_list_selects_ranges_as_windows_tells_them() {
        const DOWN: u32 = 0x28;
        const UP: u32 = 0x26;
        const IC: i32 = -101;
        const OD: i32 = -115;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_OWNERDATA);
            listview_proc(&ctx, &mut program, list, 0x102F, 20, 0);
            assert_eq!(set_item_state(&ctx, &mut program, list, 0, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED), 1);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1043, 0, 0), 0, "LVM_SETSELECTIONMARK");
            program.seen.clear();
            let steps: [(u32, bool, bool, &[(i32, i32)], u32); 14] = [
                (DOWN, true, false, &[(IC, -1), (OD, 0), (IC, 0), (IC, 1)], 2),
                (UP, true, false, &[(IC, -1), (IC, 0), (IC, 1), (IC, 0)], 1),
                (DOWN, true, true, &[(IC, -1), (OD, 0), (IC, 0), (IC, 1)], 2),
                (UP, true, true, &[(IC, -1), (IC, 0), (IC, 1), (IC, 0)], 1),
                (DOWN, false, true, &[(IC, 0), (IC, 1)], 1),
                (DOWN, true, true, &[(IC, -1), (OD, 0), (IC, 1), (IC, 2)], 3),
                (DOWN, false, false, &[(IC, -1), (IC, 2), (IC, 3)], 1),
                (UP, true, false, &[(IC, -1), (OD, 2), (IC, 3), (IC, 2)], 2),
                (DOWN, true, false, &[(IC, -1), (IC, 3), (IC, 2), (IC, 3)], 1),
                (UP, true, true, &[(IC, -1), (OD, 2), (IC, 3), (IC, 2)], 2),
                (DOWN, true, true, &[(IC, -1), (IC, 3), (IC, 2), (IC, 3)], 1),
                (UP, false, true, &[(IC, 3), (IC, 2)], 1),
                (UP, true, true, &[(IC, -1), (OD, 1), (IC, 2), (IC, 1)], 3),
                (UP, false, false, &[(IC, -1), (IC, 1), (IC, 0)], 1),
            ];
            for (step, (vk, shift, ctrl, expected, count)) in steps.into_iter().enumerate() {
                key(&ctx, &mut program, list, vk, shift, ctrl);
                assert_eq!(state_changes(&mut program), expected, "{ptr_size}: step {step}");
                assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), count, "{ptr_size}: step {step}: LVM_GETSELECTEDCOUNT");
            }
            // The range's notification: iFrom, iTo, uNewState LVIS_SELECTED.
            key(&ctx, &mut program, list, DOWN, true, false);
            assert_eq!(program.seen.iter().find(|s| s.0 == OD), Some(&Seen(OD, 0, 1, Some("2 0".into()))), "{ptr_size}");
        }
    }

    /// #765: LVM_SETITEMSTATE(-1) on a virtual list of 100 million rows:
    /// selecting them all is TRUE, one LVN_ITEMCHANGED of row -1
    /// (uNewState LVIS_SELECTED, uOldState 0, as Windows' in Wine's
    /// test_ownerdata), again too; deselecting them is one (uOldState
    /// LVIS_SELECTED), and again with none selected nothing. Shift+End
    /// selects to the last row in one LVN_ODSTATECHANGED; Ctrl+Shift+click
    /// adds a range without deselecting; LVM_GETNEXTITEM walks the ranges;
    /// LVM_SETITEMCOUNT cuts them. No row keeps a state of its own.
    #[test]
    fn a_virtual_list_selects_all_of_100_million_rows() {
        const ROWS: u32 = 100_000_000;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_OWNERDATA);
            listview_proc(&ctx, &mut program, list, 0x102F, ROWS, 0);
            program.seen.clear();
            for _ in 0..2 {
                assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_SELECTED, LVIS_SELECTED), 1);
                assert_eq!(core::mem::take(&mut program.seen), [Seen(-101, -1, 0, Some("2 0".into()))], "{ptr_size}");
                assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), ROWS);
            }
            assert_eq!(selected_ranges(&ctx, list), [(0, ROWS as usize)]);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 99_999_998, 2), 99_999_999, "LVNI_SELECTED");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 99_999_999, 2), u32::MAX);
            assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, 0, LVIS_SELECTED), 1);
            assert_eq!(core::mem::take(&mut program.seen), [Seen(-101, -1, 0, Some("0 2".into()))], "{ptr_size}");
            assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, 0, LVIS_SELECTED), 1);
            assert!(program.seen.is_empty(), "{ptr_size}: nothing was selected");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 0);
            // Row 5 clicked, then Shift+End: rows 5 to the last.
            press(&ctx, &mut program, list, 5, 0);
            program.seen.clear();
            key(&ctx, &mut program, list, 0x23, true, false);
            assert_eq!(program.seen.iter().filter(|s| s.0 == -115).cloned().collect::<Vec<_>>(), [Seen(-115, 5, ROWS as i32 - 1, Some("2 0".into()))], "{ptr_size}");
            assert_eq!(program.seen.len(), 5, "{ptr_size}: LVN_KEYDOWN, row -1, the range and the focus moving: {:?}", program.seen);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), ROWS - 5);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), ROWS - 1, "LVNI_FOCUSED: the last");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1042, 0, 0), 5, "the mark stays");
            assert!(with_list(&ctx, list, |l| l.items.states().len() <= 1), "{ptr_size}: only the focus keeps a row");
            // Ctrl+Shift+click on row 1 adds rows 1..5 (from the mark).
            key(&ctx, &mut program, list, 0x24, false, true);
            program.seen.clear();
            press(&ctx, &mut program, list, 1, MK_CONTROL | MK_SHIFT);
            assert_eq!(state_changes(&mut program)[0], (-115, 1), "{ptr_size}: no deselection first");
            assert_eq!(selected_ranges(&ctx, list), [(1, ROWS as usize)]);
            // A smaller count cuts the ranges; a row deleted moves them.
            listview_proc(&ctx, &mut program, list, 0x102F, 10, 0);
            assert_eq!(selected_ranges(&ctx, list), [(1, 10)]);
            listview_proc(&ctx, &mut program, list, 0x1008, 0, 0);
            assert_eq!(selected_ranges(&ctx, list), [(0, 9)]);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x102C, 8, LVIS_SELECTED), LVIS_SELECTED);
            // A plain click (on a selected row, let go): the selection
            // goes whole (row -1), then it.
            program.seen.clear();
            press(&ctx, &mut program, list, 3, 0);
            assert!(state_changes(&mut program).contains(&(-101, -1)), "{ptr_size}");
            assert_eq!(selected_ranges(&ctx, list), [(3, 4)]);
        }
    }

    /// #764: a press on no item dragged past the drag rectangle is a
    /// marquee (LVN_MARQUEEBEGIN first, the parent may refuse it): the
    /// rows its frame touches are selected as it moves, those it leaves
    /// go back, and with Ctrl it toggles them; no NM_CLICK. An
    /// LVS_SINGLESEL list has none. The frame is drawn while it lasts.
    #[test]
    fn a_drag_on_no_item_selects_with_a_marquee() {
        use crate::win32::RawInput;
        const MARQUEEBEGIN: i32 = -156;
        for ptr_size in [4, 8] {
            for single in [false, true] {
                let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | if single { LVS_SINGLESEL } else { 0 });
                fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["a", "b", "c", "d", "e"]);
                press(&ctx, &mut program, list, 0, 0);
                program.seen.clear();
                program.host = true;
                let (sx, sy) = {
                    let shared = ctx.shared.borrow();
                    user::client_screen_origin(&shared.gui, list)
                };
                let rect = |program: &mut Program, i: usize| item_rects(&ctx, program, list, i).unwrap().bounds;
                let (r1, r3) = (rect(&mut program, 1), rect(&mut program, 3));
                let drag = |ctx: &ApiContext, program: &mut Program, from: (i32, i32), moves: &[(i32, i32)], keys: u32| {
                    {
                        let mut shared = ctx.shared.borrow_mut();
                        shared.gui.keys[1] = 0x80;
                        shared.gui.keys[0x11] = if keys & MK_CONTROL != 0 { 0x80 } else { 0 };
                        for &(x, y) in moves {
                            shared.gui.push_input(RawInput::Move { x: sx + x, y: sy + y });
                        }
                        let last = moves.last().copied().unwrap_or(from);
                        shared.gui.push_input(RawInput::Button { x: sx + last.0, y: sy + last.1, button: 0, down: false });
                    }
                    send(ctx, program, list, 0x0201, 1 | keys, at(from.0, from.1));
                    ctx.shared.borrow_mut().gui.keys[0x11] = 0;
                };
                // From under the rows up into row 1: rows 1 to 4.
                drag(&ctx, &mut program, (50, 190), &[(50, 180), (60, r1.top + 3)], 0);
                if single {
                    assert_eq!(program.take(), vec![], "{ptr_size}: no marquee in an LVS_SINGLESEL list");
                    assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new());
                    continue;
                }
                assert_eq!(program.take(), vec![Seen(MARQUEEBEGIN, 0, 0, None)], "{ptr_size}: no NM_CLICK");
                assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2, 3, 4], "{ptr_size}");
                assert_eq!(with_list(&ctx, list, |l| l.marquee), None, "the frame goes with the button");
                // Back down to row 3: rows 1 and 2 go back.
                drag(&ctx, &mut program, (50, 190), &[(50, 180), (60, r1.top + 3), (60, r3.top + 3)], 0);
                assert_eq!(selection(&ctx, &mut program, list).0, vec![3, 4], "{ptr_size}");
                // Ctrl: toggled (3 and 4 were selected); nothing deselected first.
                drag(&ctx, &mut program, (50, 190), &[(50, 180), (60, r1.top + 3)], MK_CONTROL);
                assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2], "{ptr_size}");
                // Right of the columns: nothing touched.
                drag(&ctx, &mut program, (200, 190), &[(200, 180), (220, r1.top + 3)], 0);
                assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new(), "{ptr_size}");
                // The parent refuses it.
                program.answers.insert(MARQUEEBEGIN, 1);
                drag(&ctx, &mut program, (50, 190), &[(50, 180), (60, r1.top + 3)], 0);
                assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new(), "{ptr_size}");
                program.answers.clear();
                // (The moves after it are the program's messages.)
                assert_eq!(ctx.shared.borrow_mut().gui.input.drain(..).count(), 2);
                // Pressed and let go there: a click on no item.
                program.take();
                drag(&ctx, &mut program, (50, 190), &[(51, 191)], 0);
                assert_eq!(program.take(), vec![Seen(NM_CLICK as i32, -1, 0, None)], "{ptr_size}");
                assert_eq!(program.waits, 0, "never waited");
                // (#844: iSubItem is the column clicked, with no item
                // too; -1 past the last column.)
                assert_eq!((click_subitem(Some(Some(1))), click_subitem(Some(None)), click_subitem(None)), (1, -1, 0));

                // The small icons: the cells the frame overlaps.
                listview_proc(&ctx, &mut program, list, 0x108E, LVS_SMALLICON, 0);
                let (c1, c2) = (rect(&mut program, 1), rect(&mut program, 2));
                // (Cells of 96, three to a row of 300, #976: from past the
                // row's last cell back along the row.)
                assert_eq!((c1.top, c2.top, c1.left, c2.left), (0, 0, 96, 192));
                drag(&ctx, &mut program, (290, 8), &[(289, 8), (c1.left + 2, c1.top + 2)], 0);
                assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2], "{ptr_size}: small icons");
            }
        }
    }

    /// #776: in report view without LVS_EX_FULLROWSELECT only an item's
    /// image and label's text are it: a press right of the label or in
    /// another column is on no item (the selection goes, NM_CLICK of -1,
    /// with Ctrl it stays), and dragged it is a marquee, not
    /// LVN_BEGINDRAG. LVM_HITTEST says LVHT_NOWHERE there. With
    /// LVS_EX_FULLROWSELECT, or an LVS_OWNERDRAWFIXED list, the row is
    /// the item.
    #[test]
    fn a_press_right_of_a_report_label_is_on_no_item() {
        use crate::win32::RawInput;
        const MARQUEEBEGIN: i32 = -156;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["a", "b", "c", "d"]);
            let rects = item_rects(&ctx, &mut program, list, 1).unwrap();
            let (right, y) = (rects.text.right + 10, rects.text.top + 3);
            assert!(right < 100, "{rects:?}: in the first column");
            let in_size = 130;
            assert_eq!(hit_test(&ctx, &mut program, list, right, y, false), (-1, -1, LVHT_NOWHERE));
            assert_eq!(hit_test(&ctx, &mut program, list, rects.text.left + 1, y, false), (1, 0, LVHT_ONITEMLABEL));
            press(&ctx, &mut program, list, 1, 0);
            press(&ctx, &mut program, list, 2, MK_CONTROL);
            program.take();
            // Right of the label, and in the next column: no item.
            send(&ctx, &mut program, list, 0x0201, 1 | MK_CONTROL, at(right, y));
            assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2], "{ptr_size}: Ctrl keeps it");
            send(&ctx, &mut program, list, 0x0201, 1, at(in_size, y));
            assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new(), "{ptr_size}");
            // (#844: iSubItem is the column clicked all the same, as
            // Windows' "item -1, subitem 1" there, run 50333635996.)
            assert_eq!(program.take(), vec![Seen(NM_CLICK as i32, -1, 0, None), Seen(NM_CLICK as i32, -1, 1, None)], "{ptr_size}");
            // The right button too: NM_RCLICK of no item.
            program.host = true;
            ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x: 0, y: 0, button: 1, down: false });
            ctx.shared.borrow_mut().gui.keys[2] = 0x80;
            send(&ctx, &mut program, list, 0x0204, 2, at(right, y));
            ctx.shared.borrow_mut().gui.keys[2] = 0;
            assert_eq!(program.take().first().map(|s| (s.0, s.1)), Some((crate::win32::header::NM_RCLICK as i32, -1)), "{ptr_size}");
            // Dragged from right of row 1's label down into row 3: a marquee of rows 1 to 3.
            let (sx, sy) = user::client_screen_origin(&ctx.shared.borrow().gui, list);
            let r3 = item_rects(&ctx, &mut program, list, 3).unwrap().bounds;
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.keys[1] = 0x80;
                shared.gui.push_input(RawInput::Move { x: sx + right, y: sy + y + 6 });
                shared.gui.push_input(RawInput::Move { x: sx + right, y: sy + r3.top + 3 });
                shared.gui.push_input(RawInput::Button { x: sx + right, y: sy + r3.top + 3, button: 0, down: false });
            }
            send(&ctx, &mut program, list, 0x0201, 1, at(right, y));
            ctx.shared.borrow_mut().gui.keys[1] = 0;
            assert_eq!(program.take().iter().map(|s| s.0).collect::<Vec<_>>(), vec![MARQUEEBEGIN], "{ptr_size}: no LVN_BEGINDRAG");
            assert_eq!(selection(&ctx, &mut program, list).0, vec![1, 2, 3], "{ptr_size}");
            program.host = false;

            // LVS_EX_FULLROWSELECT: the row is the item.
            listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT);
            assert_eq!(hit_test(&ctx, &mut program, list, in_size, y, false), (1, 1, LVHT_ONITEMLABEL));
            send(&ctx, &mut program, list, 0x0201, 1, at(in_size, y));
            assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(1)), "{ptr_size}: full row");
            listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_FULLROWSELECT, 0);

            // LVS_OWNERDRAWFIXED alike.
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style |= LVS_OWNERDRAWFIXED;
            assert_eq!(hit_test(&ctx, &mut program, list, right, y, false).0, 1);
            let y2 = item_rects(&ctx, &mut program, list, 2).unwrap().text.top + 3;
            send(&ctx, &mut program, list, 0x0201, 1, at(right, y2));
            assert_eq!(selection(&ctx, &mut program, list), (vec![2], Some(2)), "{ptr_size}: owner-drawn rows");
        }
    }

    /// #764: the marquee's frame is drawn dotted over the list while it
    /// is dragged.
    #[test]
    fn the_marquee_is_drawn() {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["a"]);
        with_list(&ctx, list, |l| l.marquee = Some(crate::win32::gfx::Rect::new(10, 40, 60, 90)));
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        let pixel = |x: i32, y: i32| list_pixel(&ctx, list, x, y);
        assert_eq!(pixel(10, 40), 0, "a dot at the corner");
        assert_ne!(pixel(11, 40), 0, "then a gap");
        assert_eq!(pixel(12, 40), 0);
        assert_eq!(pixel(60, 90), 0, "the far corner");
        assert_ne!(pixel(30, 60), 0, "not inside");
        with_list(&ctx, list, |l| l.marquee = None);
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_ne!(pixel(10, 40), 0, "gone with it");
    }

    /// #764: Shift in the icon views selects the rectangle of items from
    /// the mark (Wine's SetGroupSelection); the arrows go through the
    /// grid, PgDn and PgUp a screenful; LVM_GETNEXTITEM's directions
    /// follow the grid too.
    #[test]
    fn icon_views_select_rectangles_and_move_through_their_grid() {
        const RIGHT: u32 = 0x27;
        const DOWN: u32 = 0x28;
        const LEFT: u32 = 0x25;
        let (ctx, mut program, list) = program_list(4, LVS_ICON);
        let labels: Vec<String> = (0..10).map(|i| format!("{i}")).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        // LVM_SETICONSPACING: cells of 75 x 56 (43 x 43 with no images).
        listview_proc(&ctx, &mut program, list, 0x1035, 0, 75 | 56 << 16);
        fill(&ctx, &mut program, list, &[], &labels);
        let grid = grid_of(&ctx, &mut program, list);
        assert_eq!((grid.per_row, grid.per_column), (4, 3), "75 x 56 cells in 300 x 200");
        let click = |ctx: &ApiContext, program: &mut Program, index: usize, keys: u32| {
            let rect = item_rects(ctx, program, list, index).unwrap().icon;
            send(ctx, program, list, 0x0201, 1 | keys, at(rect.left + 2, rect.top + 2));
        };
        click(&ctx, &mut program, 1, 0);
        click(&ctx, &mut program, 6, MK_SHIFT);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 5, 6], Some(6)), "the rectangle 1..6");
        click(&ctx, &mut program, 8, MK_SHIFT);
        assert_eq!(selection(&ctx, &mut program, list).0, vec![0, 1, 4, 5, 8, 9], "from the mark (1) to 8");
        // Shift+Right from 8: the rectangle 1..9.
        key(&ctx, &mut program, list, RIGHT, true, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 5, 9], Some(9)));
        // The arrows: a row of the grid down, an item along it.
        key(&ctx, &mut program, list, LEFT, false, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![8], Some(8)));
        key(&ctx, &mut program, list, LEFT, false, false);
        assert_eq!(selection(&ctx, &mut program, list).1, Some(8), "the row starts");
        key(&ctx, &mut program, list, 0x26, false, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![4], Some(4)));
        key(&ctx, &mut program, list, DOWN, false, false);
        key(&ctx, &mut program, list, DOWN, false, false);
        assert_eq!(selection(&ctx, &mut program, list).1, Some(8), "no item below");
        key(&ctx, &mut program, list, 0x21, false, false);
        assert_eq!(selection(&ctx, &mut program, list).1, Some(0), "PgUp: a screenful back");
        key(&ctx, &mut program, list, 0x22, false, false);
        assert_eq!(selection(&ctx, &mut program, list).1, Some(9), "PgDn: to the last");
        // LVM_GETNEXTITEM: LVNI_BELOW, LVNI_TORIGHT, LVNI_ABOVE, LVNI_TOLEFT.
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 1, 0x200), 5);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 1, 0x800), 2);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 3, 0x800), u32::MAX);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 5, 0x100), 1);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 5, 0x400), 4);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, 1, 0x200 | 2), 9, "below and selected");
        // The list view: Right goes a column.
        let (ctx, mut program, list) = program_list(4, LVS_LIST);
        let labels: Vec<String> = (0..40).map(|i| format!("{i}")).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        fill(&ctx, &mut program, list, &[], &labels);
        let per_column = grid_of(&ctx, &mut program, list).per_column;
        key(&ctx, &mut program, list, 0x24, false, false);
        key(&ctx, &mut program, list, RIGHT, false, false);
        assert_eq!(selection(&ctx, &mut program, list).1, Some(per_column), "a column on");
    }

    /// #764: PgDn and PgUp in the report view: to the bottom (top) row
    /// shown, then a page on, scrolling; Shift selects the page.
    #[test]
    fn page_keys_page_the_report_view() {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        let labels: Vec<String> = (0..40).map(|i| format!("{i}")).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        fill(&ctx, &mut program, list, &[("Name", 100)], &labels);
        let page = visible_rows(&ctx, list);
        assert!(page > 3 && page < 20, "{page}");
        key(&ctx, &mut program, list, 0x24, false, false);
        key(&ctx, &mut program, list, 0x22, false, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![page - 1], Some(page - 1)), "the bottom row shown");
        key(&ctx, &mut program, list, 0x22, false, false);
        assert_eq!(selection(&ctx, &mut program, list).1, Some(2 * page - 2), "a page on");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1027, 0, 0) as usize, page - 1, "scrolled to it");
        key(&ctx, &mut program, list, 0x21, false, false);
        assert_eq!(selection(&ctx, &mut program, list).1, Some(page - 1), "PgUp: the top row shown");
        key(&ctx, &mut program, list, 0x22, true, false);
        assert_eq!(selection(&ctx, &mut program, list).0, (page - 1..=2 * page - 2).collect::<Vec<_>>(), "Shift: the page selected");
        for _ in 0..10 {
            key(&ctx, &mut program, list, 0x22, false, false);
        }
        assert_eq!(selection(&ctx, &mut program, list).1, Some(39), "never past the last");
        // Left and Right move nothing in the report view.
        key(&ctx, &mut program, list, 0x25, false, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![39], Some(39)));
    }

    /// #532: NMLISTVIEW's iItem follows its 24-byte NMHDR in a 64-bit
    /// process (it was read 4 bytes early).
    #[test]
    fn nmlistview_is_laid_out_as_windows_does() {
        use crate::win32::x64::NMLISTVIEW;
        assert_eq!((NMLISTVIEW.size(false), NMLISTVIEW.size(true)), (44, 64));
        let memory = crate::win32::nt6::testing::Sparse::new(8);
        let view = crate::win32::x64::View::new(&memory, &NMLISTVIEW, 0);
        assert_eq!((view.at(4), view.at(5), view.at(11)), (24, 28, 56));
        let memory = crate::win32::nt6::testing::Sparse::new(4);
        let view = crate::win32::x64::View::new(&memory, &NMLISTVIEW, 0);
        assert_eq!((view.at(4), view.at(5), view.at(11)), (12, 16, 40));
    }

    // ── Column order and dragging (#605), alignment (#606), the header's
    // custom and owner drawing (#607) ──

    const HDN_BEGINDRAG: i32 = -310;
    const HDN_ENDDRAG: i32 = -311;

    /// LVM_GETCOLUMNORDERARRAY's answer.
    fn column_order_of(ctx: &ApiContext, program: &mut Program, list: u32, count: u32) -> Vec<u32> {
        let array = 0x7_4000;
        assert_eq!(listview_proc(ctx, program, list, 0x103B, count, array), 1, "LVM_GETCOLUMNORDERARRAY");
        (0..count).map(|i| program.read_u32(array + 4 * i).unwrap()).collect()
    }

    fn subitem_rect(ctx: &ApiContext, program: &mut Program, list: u32, item: u32, sub: u32) -> crate::win32::gfx::Rect {
        let rect = 0x7_5000;
        let _ = program.write_u32(rect, LVIR_BOUNDS);
        let _ = program.write_u32(rect + 4, sub);
        assert_eq!(listview_proc(ctx, program, list, 0x1038, item, rect), 1);
        crate::win32::gdi::read_rect(program, rect).unwrap()
    }

    /// #605: LVM_SETCOLUMNORDERARRAY puts the columns in the header's
    /// order (HDM_GETORDERARRAY, LVM_GETCOLUMNORDERARRAY say it, a wrong
    /// array is refused); the cells, the item's label (the first column's,
    /// wherever it is) and the hit tests follow it; LVCF_ORDER sets a
    /// column's place (LVM_SETCOLUMN, LVM_INSERTCOLUMN) and LVM_GETCOLUMN
    /// gives it. In both layouts.
    #[test]
    fn the_columns_follow_the_headers_order() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60), ("Kind", 80)], &["One", "Two"]);
            assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![0, 1, 2]);
            let array = 0x7_4100;
            for (i, index) in [2u32, 0, 1].into_iter().enumerate() {
                let _ = program.write_u32(array + 4 * i as u32, index);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x103A, 3, array), 1, "LVM_SETCOLUMNORDERARRAY");
            assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![2, 0, 1], "{ptr_size}");
            let header = header_of(&ctx, list);
            let hd_array = 0x7_4200;
            assert_eq!(send(&ctx, &mut program, header, 0x1211, 3, hd_array), 1, "HDM_GETORDERARRAY");
            assert_eq!(program.read_u32(hd_array), Some(2));
            // Kind first (0..80), then Name (80..180), then Size.
            let height = ListFont::of(&ctx, list).header_height();
            let row = ListFont::of(&ctx, list).row_height(None);
            use crate::win32::gfx::Rect;
            assert_eq!(subitem_rect(&ctx, &mut program, list, 0, 2), Rect::new(0, height, 80, height + row));
            assert_eq!(subitem_rect(&ctx, &mut program, list, 0, 1), Rect::new(180, height, 240, height + row));
            let label = 0x7_5100;
            let _ = program.write_u32(label, LVIR_LABEL);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100E, 1, label), 1);
            let label = crate::win32::gdi::read_rect(&mut program, label).unwrap();
            assert_eq!((label.left, label.right), (82, 180), "the label in the first column's cell");
            let y = height + row + row / 2;
            assert_eq!(hit_test(&ctx, &mut program, list, 10, y, true), (1, 2, LVHT_ONITEMLABEL), "Kind is on the left");
            assert_eq!(hit_test(&ctx, &mut program, list, 85, y, false).0, 1, "the label where Name is");
            assert_eq!(hit_test(&ctx, &mut program, list, 200, y, true), (1, 1, LVHT_ONITEMLABEL));
            // The header's titles in that order.
            let rect = 0x7_0000;
            send(&ctx, &mut program, header, 0x1207, 0, rect);
            assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(Rect::new(80, 0, 180, height)));
            // A wrong array (a column twice) changes nothing.
            for (i, index) in [0u32, 0, 1].into_iter().enumerate() {
                let _ = program.write_u32(array + 4 * i as u32, index);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x103A, 3, array), 0);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x103B, 2, 0x7_4000), 0, "too small an array");
            // LVM_GETCOLUMN's iOrder; LVM_SETCOLUMN's LVCF_ORDER.
            let column = 0x5_0000;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
            view.set(&mut program, 0, LVCF_ORDER);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x105F, 0, column), 1);
            assert_eq!(view.get32(&mut program, 7), 1, "Name is second");
            view.set(&mut program, 7, 2);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1060, 2, column), 1);
            assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![0, 1, 2], "Kind put last");
            // LVM_INSERTCOLUMN with LVCF_ORDER 0: first, the others after.
            program.write_bytes(0x6_F000, &crate::win32::nt6::testing::wide("Date")).unwrap();
            for (field, value) in [(0, 0x7 | LVCF_ORDER), (1, 0), (2, 50), (3, 0x6_F000), (7, 0)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1061, 3, column), 3);
            assert_eq!(column_order_of(&ctx, &mut program, list, 4), vec![3, 0, 1, 2]);
            assert_eq!(subitem_rect(&ctx, &mut program, list, 0, 1).left, 150);
        }
    }

    /// #605: with LVS_EX_HEADERDRAGDROP (the header's HDS_DRAGDROP) a
    /// title pressed and dragged sideways past SM_CXDRAG is HDN_BEGINDRAG;
    /// let go, HDN_ENDDRAG with the order it goes to (a place right of it
    /// counted without it), then NM_RELEASEDCAPTURE, no click; the column
    /// moves unless HDN_ENDDRAG is answered TRUE. Without the style the
    /// list refuses HDN_BEGINDRAG and nothing moves. In both layouts.
    #[test]
    fn a_title_dragged_sideways_moves_its_column() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60), ("Kind", 80)], &["One"]);
            let header = header_of(&ctx, list);
            let drag_drop = crate::win32::header::HDS_DRAGDROP;
            assert_eq!(ctx.shared.borrow().gui.window(header).unwrap().style & drag_drop, 0);
            listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_HEADERDRAGDROP, LVS_EX_HEADERDRAGDROP);
            assert_eq!(ctx.shared.borrow().gui.window(header).unwrap().style & drag_drop, drag_drop, "LVS_EX_HEADERDRAGDROP is HDS_DRAGDROP");
            program.take();
            // Name dragged into Kind's right half: after it, order 2.
            send(&ctx, &mut program, header, 0x0201, 0, at(30, 5));
            send(&ctx, &mut program, header, 0x0200, 1, at(32, 5));
            assert_eq!(program.take(), vec![], "not yet: under SM_CXDRAG");
            send(&ctx, &mut program, header, 0x0200, 1, at(40, 5));
            assert_eq!(program.take(), vec![Seen(HDN_BEGINDRAG, 0, -1, None)], "{ptr_size}");
            send(&ctx, &mut program, header, 0x0200, 1, at(220, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(220, 5));
            assert_eq!(program.take(), vec![Seen(HDN_ENDDRAG, 0, 2, None), Seen(-16, 0, 0, None)], "{ptr_size}");
            assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![1, 2, 0]);
            assert_eq!(subitem_rect(&ctx, &mut program, list, 0, 2).left, 60);
            // Kind (60..140) dropped on Size's left half: first.
            send(&ctx, &mut program, header, 0x0201, 0, at(100, 5));
            send(&ctx, &mut program, header, 0x0200, 1, at(10, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(10, 5));
            assert_eq!(program.take(), vec![Seen(HDN_BEGINDRAG, 2, -1, None), Seen(HDN_ENDDRAG, 2, 0, None), Seen(-16, 0, 0, None)]);
            assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![2, 1, 0]);
            // Refused when dropped: it stays.
            program.answers.insert(HDN_ENDDRAG, 1);
            send(&ctx, &mut program, header, 0x0201, 0, at(10, 5));
            send(&ctx, &mut program, header, 0x0200, 1, at(230, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(230, 5));
            assert_eq!(program.take(), vec![Seen(HDN_BEGINDRAG, 2, -1, None), Seen(HDN_ENDDRAG, 2, 2, None), Seen(-16, 0, 0, None)]);
            assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![2, 1, 0]);
            program.answers.clear();
            // A press let go where it was is still a click.
            send(&ctx, &mut program, header, 0x0201, 0, at(10, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(11, 5));
            assert_eq!(program.take(), vec![Seen(LVN_COLUMNCLICK as i32, -1, 2, None), Seen(HDN_ITEMCLICK, 2, -1, None), Seen(-16, 0, 0, None)]);
            // Without LVS_EX_HEADERDRAGDROP the list refuses the drag (a
            // header given HDS_DRAGDROP by hand): nothing moves.
            listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_HEADERDRAGDROP, 0);
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= drag_drop;
            send(&ctx, &mut program, header, 0x0201, 0, at(10, 5));
            send(&ctx, &mut program, header, 0x0200, 1, at(230, 5));
            send(&ctx, &mut program, header, 0x0202, 0, at(230, 5));
            assert_eq!(program.take(), vec![Seen(-16, 0, 0, None)]);
            assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![2, 1, 0]);
        }
    }

    /// The drop place and order of a title dragged (#605): before an
    /// item's middle is before it; the order counts the dragged item out
    /// when it goes right.
    #[test]
    fn a_dropped_title_goes_to_the_nearest_divider() {
        let mut header = crate::win32::header::Header::default();
        for (i, width) in [100, 60, 80].into_iter().enumerate() {
            header.insert(i, crate::win32::header::HeaderItem { width, ..Default::default() }, None);
        }
        assert_eq!([-5, 49, 50, 129, 130, 199, 200, 400].map(|x| header.drop_place(x, 20)), [0, 0, 1, 1, 2, 2, 3, 3]);
        assert_eq!([0, 1, 2, 3].map(|place| header.order_at(0, place)), [0, 0, 1, 2]);
        assert_eq!([0, 1, 2, 3].map(|place| header.order_at(2, place)), [0, 1, 2, 2]);
        header.move_to(0, 2);
        assert_eq!(header.order, vec![1, 2, 0]);
        header.move_to(0, 9);
        assert_eq!(header.order, vec![1, 2, 0]);
    }

    /// #606: a subitem's text sits by its column's format: 6 in from the
    /// cell's left, 6 in from its right (LVCFMT_RIGHT) or in the middle
    /// (LVCFMT_CENTER), cut to the room with an ellipsis; the first
    /// column is left-aligned whatever its format; a column moved (#605)
    /// takes its format along. The bitmap face and a TrueType one.
    #[test]
    fn report_cells_follow_their_columns_alignment() {
        let ctx = ApiContext::default();
        let columns: Vec<(Vec<u16>, i32)> = vec![(units("Name"), 100), (units("Size"), 80), (units("Kind"), 90)];
        let mut item = ListItem::default();
        item.set_text(0, Some(units("a.txt")));
        item.set_text(1, Some(units("12 KB")));
        item.set_text(2, Some(units("Text")));
        let mut fonts = vec![ListFont { ctx: ctx.clone(), handle: 0, truetype: None, lines: false }];
        if let Some((handle, truetype)) = dejavu(&ctx) {
            fonts.push(ListFont { ctx: ctx.clone(), handle, truetype: Some(truetype), lines: false });
        }
        for font in fonts {
            let mut layout = ReportLayout::in_order(font.header_height(), font.row_height(None), &columns, 400);
            layout.formats = vec![LVCFMT_RIGHT, LVCFMT_RIGHT, LVCFMT_CENTER];
            let texts = report_texts(&layout, &font, std::slice::from_ref(&item), false, false);
            let x: Vec<i32> = texts.iter().map(|t| t.x).collect();
            let (size, kind) = (font.width(&units("12 KB")), font.width(&units("Text")));
            assert_eq!(x, vec![4, 180 - 6 - size, 180 + 6 + (90 - 12 - kind) / 2], "left (the first column), right, centre");
            // Moved: Kind first (0..90), Name, then Size (190..270).
            layout.order = vec![2, 0, 1];
            let texts = report_texts(&layout, &font, std::slice::from_ref(&item), false, false);
            let x: Vec<i32> = texts.iter().map(|t| t.x).collect();
            assert_eq!(x, vec![94, 270 - 6 - size, 6 + (90 - 12 - kind) / 2]);
            // Too narrow: cut to the room, still against the right.
            let narrow: Vec<(Vec<u16>, i32)> = vec![(units("Name"), 100), (units("Size"), 40)];
            let mut layout = ReportLayout::in_order(font.header_height(), font.row_height(None), &narrow, 400);
            layout.formats = vec![0, LVCFMT_RIGHT];
            let (at, shown, clip) = layout.subitem_text(&font, 0, 1, &units("1234567 KB")).unwrap();
            assert!(shown.ends_with(&units("...")) && font.width(&shown) <= 40 - 12, "{:?}", String::from_utf16_lossy(&shown));
            assert_eq!((at + font.width(&shown), clip.left, clip.right), (140 - 6, 100, 138));
        }
    }

    /// #606: a column inserted LVCFMT_RIGHT or LVCFMT_CENTER keeps that
    /// format in its header item (HDF_RIGHT, HDF_CENTER), which the
    /// list's layout takes; the first column's is left.
    #[test]
    fn a_columns_format_is_its_header_items() {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        let column = 0x5_0000;
        for (index, fmt) in [LVCFMT_RIGHT, LVCFMT_RIGHT, LVCFMT_CENTER].into_iter().enumerate() {
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
            for (field, value) in [(0, 0x3), (1, fmt), (2, 60)] {
                view.set(&mut program, field, value);
            }
            listview_proc(&ctx, &mut program, list, 0x1061, index as u32, column);
        }
        let columns = with_list(&ctx, list, |l| l.columns.clone());
        let layout = report_layout(&ctx, list, &columns);
        assert_eq!(layout.formats.iter().map(|f| f & 3).collect::<Vec<_>>(), vec![0, LVCFMT_RIGHT, LVCFMT_CENTER]);
    }

    /// The header made the parent's own (as a program subclassing the
    /// list hears it, WinForms' ListView): its notifications go straight
    /// to the program.
    fn header_to_program(ctx: &ApiContext, list: u32) -> u32 {
        let header = header_of(ctx, list);
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().parent = PARENT;
        header
    }

    fn cd(stage: u32, item: i32, rect: (i32, i32, i32, i32), state: u32, lparam: u32) -> Seen {
        Seen(-12, stage as i32, item, Some(format!("{} {} {} {} {state} {lparam:x}", rect.0, rect.1, rect.2, rect.3)))
    }

    /// #607: painting the header asks its parent NM_CUSTOMDRAW: the
    /// whole (CDDS_PREPAINT, the client rectangle); answered
    /// CDRF_NOTIFYITEMDRAW, each item left to right (CDDS_ITEMPREPAINT,
    /// its rectangle, index and lParam), and CDRF_NOTIFYPOSTPAINT the
    /// whole after (CDDS_POSTPAINT) and an item after it; items skipped
    /// (CDRF_SKIPDEFAULT) get no post-paint. The list hands none of it on
    /// to its own parent. In both layouts.
    #[test]
    fn the_header_asks_its_parent_to_custom_draw() {
        use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT};
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
            let header = header_of(&ctx, list);
            let h = ListFont::of(&ctx, list).header_height();
            program.take();
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(program.take(), vec![], "the list keeps its header's custom drawing");
            header_to_program(&ctx, list);
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(program.take(), vec![cd(CDDS_PREPAINT, 0, (0, 0, 300, h), 0, 0), cd(CDDS_ITEMPREPAINT, 0, (0, 0, 100, h), 0, 0), cd(CDDS_ITEMPREPAINT, 1, (100, 0, 160, h), 0, 0)], "{ptr_size}");
            // Items in the header's order, with their lParam; post-paints.
            let array = 0x7_4100;
            let _ = program.write_u32(array, 1);
            let _ = program.write_u32(array + 4, 0);
            listview_proc(&ctx, &mut program, list, 0x103A, 2, array);
            crate::win32::header::with_header(&ctx, header, |h| h.items[1].lparam = 0xBEEF);
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
            program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYPOSTPAINT);
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(
                program.take(),
                vec![
                    cd(CDDS_PREPAINT, 0, (0, 0, 300, h), 0, 0),
                    cd(CDDS_ITEMPREPAINT, 1, (0, 0, 60, h), 0, 0xBEEF),
                    cd(CDDS_ITEMPOSTPAINT, 1, (0, 0, 60, h), 0, 0xBEEF),
                    cd(CDDS_ITEMPREPAINT, 0, (60, 0, 160, h), 0, 0),
                    cd(CDDS_ITEMPOSTPAINT, 0, (60, 0, 160, h), 0, 0),
                    cd(CDDS_POSTPAINT, 0, (0, 0, 300, h), 0, 0)
                ],
                "{ptr_size}"
            );
            program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTPAINT);
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(program.take().iter().filter(|s| s.1 == CDDS_ITEMPOSTPAINT as i32).count(), 0, "skipped: no post-paint");
            // A pressed title is CDIS_SELECTED.
            program.draw_answers.insert(CDDS_ITEMPREPAINT, 0);
            send(&ctx, &mut program, header, 0x0201, 0, at(80, 5));
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert!(program.take().contains(&cd(CDDS_ITEMPREPAINT, 0, (60, 0, 160, h), 1, 0)));
            send(&ctx, &mut program, header, 0x0202, 0, at(80, 5));
            // CDRF_SKIPDEFAULT at the start: no items asked.
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW);
            program.take();
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(program.take().len(), 1);
        }
    }

    /// #607: an HDF_OWNERDRAW item is drawn by the parent (WM_DRAWITEM:
    /// ODT_HEADER, the header's id, the item, ODS_SELECTED when pressed,
    /// the header, its rectangle and lParam), the others by the header.
    #[test]
    fn an_owner_drawn_header_item_is_drawn_by_its_parent() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
            let header = header_to_program(&ctx, list);
            let h = ListFont::of(&ctx, list).header_height();
            crate::win32::header::with_header(&ctx, header, |hd| {
                hd.items[1].fmt |= crate::win32::header::HDF_OWNERDRAW;
                hd.items[1].lparam = 0x77;
            });
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            let id = ctx.shared.borrow().gui.window(header).unwrap().id;
            assert_eq!(program.drawn, vec![(crate::win32::header::ODT_HEADER, id, 1, 0, header, crate::win32::gfx::Rect::new(100, 0, 160, h), 0x77)], "{ptr_size}");
            program.drawn.clear();
            send(&ctx, &mut program, header, 0x0201, 0, at(130, 5));
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(program.drawn.iter().map(|d| d.3).collect::<Vec<_>>(), vec![1], "ODS_SELECTED");
        }
    }

    /// #607: an item whose text is LPSTR_TEXTCALLBACK (or image
    /// I_IMAGECALLBACK) is asked of the parent when shown or got
    /// (HDN_GETDISPINFO: the item, the mask of what is wanted, a buffer),
    /// in its character set, every time unless it answers
    /// HDI_DI_SETITEM, which keeps the answer. A list's header asks
    /// through the list, which hands it to its parent. Both layouts.
    #[test]
    fn a_callback_title_is_asked_of_the_parent() {
        use crate::win32::header::{CALLBACK, HDI_DI_SETITEM, HDI_IMAGE, HDI_TEXT, HDITEM};
        for ptr_size in [4, 8] {
            for through_list in [false, true] {
                let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
                fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
                let header = if through_list { header_of(&ctx, list) } else { header_to_program(&ctx, list) };
                let item = 0x7_1000;
                let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
                for (field, value) in [(0, HDI_TEXT | HDI_IMAGE), (2, CALLBACK), (7, CALLBACK)] {
                    hditem.set(&mut program, field, value);
                }
                assert_eq!(send(&ctx, &mut program, header, 0x120C, 1, item), 1);
                program.take();
                program.dispinfo = ("Bytes".into(), 3, 0);
                // HDM_GETITEMW asks.
                for (field, value) in [(0, HDI_TEXT | HDI_IMAGE), (2, 0x7_2000), (4, 32), (7, 0)] {
                    hditem.set(&mut program, field, value);
                }
                assert_eq!(send(&ctx, &mut program, header, 0x120B, 1, item), 1);
                // The parent is ANSI: -309 (through the list too, which
                // takes Unicode from its header).
                assert_eq!(program.take(), vec![Seen(-309, 1, (HDI_TEXT | HDI_IMAGE) as i32, None)], "{ptr_size} {through_list}");
                assert_eq!((crate::win32::nt6::read_text(&mut program, 0x7_2000, true).as_str(), hditem.get32(&mut program, 7)), ("Bytes", 3));
                // Painting asks again; HDI_DI_SETITEM keeps the answer.
                program.dispinfo = ("Octets".into(), 2, HDI_DI_SETITEM);
                crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
                assert_eq!(program.take().iter().filter(|s| s.0 == -309).count(), 1);
                crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
                assert_eq!(program.take().iter().filter(|s| s.0 == -309).count(), 0, "kept");
                let kept = crate::win32::header::with_header(&ctx, header, |h| h.items[1].clone());
                assert_eq!((kept.text.as_slice(), kept.image, kept.callback), (&units("Octets")[..], 2, 0));
            }
        }
    }

    /// #607: NMCUSTOMDRAW and NMHDDISPINFO in Windows' layouts: the stage
    /// after a 24-byte NMHDR on 64-bit, the DC, the rectangle, the item;
    /// HDN_GETDISPINFO's codes, ANSI and Unicode, and the drag codes one
    /// for both.
    #[test]
    fn custom_draw_and_dispinfo_structures_have_windows_layouts() {
        use crate::win32::header::*;
        assert_eq!((NMCUSTOMDRAW.size(false), NMCUSTOMDRAW.size(true)), (48, 80));
        assert_eq!((NMHDDISPINFO.size(false), NMHDDISPINFO.size(true)), (36, 56));
        for (ptr_size, at) in [(4, [12, 16, 20, 36, 40, 44]), (8, [24, 32, 40, 56, 64, 72])] {
            let memory = crate::win32::nt6::testing::Sparse::new(ptr_size);
            let view = crate::win32::x64::View::new(&memory, &NMCUSTOMDRAW, 0);
            assert_eq!([NMCD_STAGE, NMCD_HDC, NMCD_RECT, NMCD_ITEM, NMCD_STATE, NMCD_LPARAM].map(|f| view.at(f)), at);
        }
        let memory = crate::win32::nt6::testing::Sparse::new(8);
        let view = crate::win32::x64::View::new(&memory, &NMHDDISPINFO, 0);
        assert_eq!([NMHDI_ITEM, NMHDI_MASK, NMHDI_TEXT, NMHDI_CCH, NMHDI_IMAGE, NMHDI_LPARAM].map(|f| view.at(f)), [24, 28, 32, 40, 44, 48]);
        assert_eq!(ansi_code(HDN_GETDISPINFOW), -309i32 as u32);
        assert_eq!(wide_code(-309i32 as u32), HDN_GETDISPINFOW);
        for code in -319..=-310 {
            assert_eq!((ansi_code(code as u32), wide_code(code as u32)), (code as u32, code as u32));
        }
    }

    /// #607: the DC a parent custom-draws in starts in the header's font
    /// and text colour; what it selects and sets (CDRF_NEWFONT) is read
    /// back.
    #[test]
    fn custom_drawing_starts_in_the_headers_font_and_colour() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hdc = crate::win32::gdi::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("CreateCompatibleDC".into()), &[0]).unwrap().value;
        assert_eq!(crate::win32::header::dc_font_colour(&ctx, hdc, Some((0x1234, 0x102030))), (0x1234, 0x102030));
        ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc).unwrap().attrs.text_color = 0x0000FF; // COLORREF red
        assert_eq!(crate::win32::header::dc_font_colour(&ctx, hdc, None), (0x1234, 0xFF0000));
    }

    /// The colour of the list's client pixel (x, y), as painted.
    fn list_pixel(ctx: &ApiContext, list: u32, x: i32, y: i32) -> u32 {
        let mut shared = ctx.shared.borrow_mut();
        let (ox, oy) = user::with_painter(&mut shared, list, true, |p| (p.ox, p.oy)).unwrap();
        shared.gdi.surfaces.get(&PARENT).and_then(|s| s.get(x + ox, y + oy)).unwrap()
    }

    /// #171: a small-icon list draws each item's image from its small
    /// image list (LVM_SETIMAGELIST LVSIL_SMALL, the item's iImage) left
    /// of its label, as WinForms' ListView with an ImageList shows its
    /// red, lime and blue squares; an item whose image the list lacks has
    /// none. Both layouts.
    #[test]
    fn a_small_icon_list_draws_its_items_images() {
        use crate::win32::{commctrl::{ImageList, ImageLists}, icon::IconImage};
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_SMALLICON);
            let colours = [0xFF0000, 0x00FF00, 0x0000FF];
            let mut images = ImageList::new(16, 16, 0, 4, 4);
            images.push(colours.iter().map(|&c| IconImage { width: 16, height: 16, pixels: vec![Some(c); 256] }).collect());
            let handle = 0x00A1_0001;
            ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(handle, images);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1003, 1, handle), 0, "LVM_SETIMAGELIST");
            fill(&ctx, &mut program, list, &[], &["One", "Two", "Three", "None"]);
            let item = 0x5_1000;
            for (index, image) in [0u32, 1, 2, 7].into_iter().enumerate() {
                let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
                for (field, value) in [(0, LVIF_IMAGE), (1, index as u32), (2, 0), (7, image)] {
                    view.set(&mut program, field, value);
                }
                assert_eq!(listview_proc(&ctx, &mut program, list, 0x104C, 0, item), 1, "{ptr_size}: LVM_SETITEMW");
            }
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            let (width, height) = client_size(&ctx, list);
            let count = |colour: u32| (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).filter(|&(x, y)| list_pixel(&ctx, list, x, y) == colour).count();
            for colour in colours {
                assert_eq!(count(colour), 256, "{ptr_size}: the {colour:06x} square, once");
            }
            // Each left of its label, in its item's cell: the first at the
            // list's left, the second beside it.
            assert_eq!(list_pixel(&ctx, list, 8, 8), 0xFF0000, "{ptr_size}: the first item's image");
        }
    }

    /// #723: DI_GETDRAGIMAGE ("ShellGetDragImage", as the source
    /// helper's InitializeFromWindow sends it) fills the SHDRAGIMAGE with
    /// a 32-bit bitmap of the selected items' images and labels as the
    /// list draws them, translucent, see-through between them, the
    /// pointer's place in it; with nothing selected, nothing. Both
    /// layouts.
    #[test]
    fn a_list_answers_the_shells_drag_image_with_its_selected_items() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One", "Two", "Three"]);
            let message = crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, "ShellGetDragImage");
            let info = 0x7_8000;
            assert_eq!(send(&ctx, &mut program, list, message, 0, info), 0, "{ptr_size}: nothing selected");
            with_list(&ctx, list, |l| {
                l.items.set_state(0, LVIS_SELECTED);
                l.items.set_state(2, LVIS_SELECTED);
            });
            invalidate_control(&ctx, list);
            let (first, last) = (item_rects(&ctx, &mut program, list, 0).unwrap().text, item_rects(&ctx, &mut program, list, 2).unwrap().text);
            // The pointer on the first label, two pixels in.
            let (sx, sy) = user::client_screen_origin(&ctx.shared.borrow().gui, list);
            ctx.shared.borrow_mut().gui.cursor = (sx + first.left + 2, sy + first.top + 2);
            assert_eq!(send(&ctx, &mut program, list, message, 0, info), 1, "{ptr_size}");
            let word = |program: &mut Program, at: u32| program.read_u32(info + at).unwrap() as i32;
            let bounds = first.union(&last);
            assert_eq!((word(&mut program, 0), word(&mut program, 4)), (bounds.width(), bounds.height()), "{ptr_size}: the box of both");
            assert_eq!((word(&mut program, 8), word(&mut program, 12)), (first.left + 2 - bounds.left, 2), "{ptr_size}: the pointer's place");
            let bitmap = program.read_ptr(info + 16).unwrap() as u32;
            assert_eq!(program.read_u32(info + 16 + ptr_size).unwrap(), 0xFFFF_FFFF, "no colour key");
            let image = crate::win32::gdi::bitmap_argb(&ctx, &mut program, bitmap).expect("a bitmap");
            assert!(image.alpha && image.bits_per_pixel == 32);
            // Each pixel of a label as the list shows it, translucent.
            for (x, y) in [(first.left + 1, first.top + 1), (last.left + 3, last.bottom - 2)] {
                let drawn = list_pixel(&ctx, list, x, y);
                let got = image.get(x - bounds.left, y - bounds.top).unwrap();
                assert_eq!(got >> 24, DRAG_ALPHA, "{ptr_size}");
                assert_eq!(got & 0xFF_FFFF, premultiply(DRAG_ALPHA << 24 | drawn) & 0xFF_FFFF, "{ptr_size}: ({x}, {y})");
            }
            // The row between (not selected): see-through.
            let middle = item_rects(&ctx, &mut program, list, 1).unwrap().text;
            assert_eq!(image.get(middle.left + 2 - bounds.left, middle.top + 2 - bounds.top), Some(0), "{ptr_size}");
        }
    }

    /// #723: LVM_CREATEDRAGIMAGE: an image list of one image, the item's
    /// label as the list draws it, and its upper left in the list.
    #[test]
    fn a_list_makes_a_drag_image_of_an_item() {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        let text = item_rects(&ctx, &mut program, list, 1).unwrap().text;
        let handle = listview_proc(&ctx, &mut program, list, LVM_CREATEDRAGIMAGE, 1, 0x7_9000);
        assert_ne!(handle, 0);
        assert_eq!((program.read_u32(0x7_9000).unwrap() as i32, program.read_u32(0x7_9004).unwrap() as i32), (text.left, text.top));
        let lists = ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().clone();
        let images = &lists[&handle].images;
        assert_eq!(images.len(), 1);
        assert_eq!((images[0].width, images[0].height), (text.width(), text.height()));
        assert_eq!(images[0].pixels[(images[0].width + 1) as usize], Some(list_pixel(&ctx, list, text.left + 1, text.top + 1)));
        assert_eq!(listview_proc(&ctx, &mut program, list, LVM_CREATEDRAGIMAGE, 9, 0), 0, "no such item");
    }

    fn lv_cd(stage: u32, item: i32, rect: (i32, i32, i32, i32), state: u32, lparam: u32, sub: Option<u32>) -> Seen {
        let more = format!("{} {} {} {} {state} {lparam:x}", rect.0, rect.1, rect.2, rect.3);
        Seen(-12, stage as i32, item, Some(match sub {
            Some(sub) => format!("{more} sub {sub}"),
            None => more,
        }))
    }

    /// #890 (Windows, run 50469593390, scripts/windows-oracle/
    /// labels890.c, comctl32 version 5, DejaVu Sans 16): a list-mode
    /// item's label is TextOut's line, cut with "..." to the width
    /// DrawText's kerned line of it would have, so every label a pair of
    /// whose letters kerns loses its end, in a column however wide. Each
    /// text below is what Windows drew (by its ink: "AVATAR To of..." 122
    /// pixels, "A..." 24, "T..." 22, "Tofu To ..." 77, "WAVE...." 66,
    /// "LTV VAT ..." 82, "nnAV..." 54, "AVAT..." 55, "AVATAR T..." 91 in
    /// a column set to 100). Version 6 draws DrawText's line, whole.
    #[test]
    fn version_5_cuts_a_list_mode_label_to_the_width_of_draw_texts_line() {
        let ctx = ApiContext::default();
        let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"DejaVu Sans".to_vec() };
        let handle = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        let font = ListFont::of_handle(&ctx, handle);
        // (OTW's advances of the font are not Windows' to the pixel, so
        // the rule is held to the font's own widths: with Windows' 128
        // and 136 for the first text it gives the strings above.)
        let dots = font.extent_width(&units("..."));
        let cut_to = |text: &str, rect: i32| {
            let all = units(text);
            let label = font.list_mode_label(&all, rect);
            let room = font.line_width(&all).min(rect - 4);
            if font.extent_width(&all) <= room {
                assert_eq!(label, all, "{text:?} in {rect}: whole");
                return all.len();
            }
            let kept = label.len() - 3;
            assert_eq!(label, [&all[..kept], &units("...")[..]].concat(), "{text:?} in {rect}");
            assert!(kept >= 1 && kept < all.len(), "{text:?} in {rect}: one character at least");
            assert!(kept == 1 || font.extent_width(&all[..kept]) + dots <= room, "{text:?} in {rect}: it fits");
            assert!(kept + 1 == all.len() || font.extent_width(&all[..kept + 1]) + dots > room, "{text:?} in {rect}: no more would");
            kept
        };
        // The label rectangle is DrawText's line and 12, 96 at least.
        let rect = |text: &str| (font.line_width(&units(text)) + 12).max(96);
        for text in ["AVATAR To office", "AVATAR To offic", "AVATAR To offi", "AVATAR", "AVA", "AV", "To", "Tofu To you", "WAVE.AVI", "LTV VAT 11", "nnAVnn"] {
            let kerns = font.line_width(&units(text)) < font.extent_width(&units(text));
            assert_eq!(cut_to(text, rect(text)) < text.len(), kerns, "{text:?} is cut when it kerns");
        }
        assert!(cut_to("AVATAR To office", rect("AVATAR To office")) < 16);
        assert!(cut_to("AV", 96) <= 2 && cut_to("To", 96) <= 2);
        assert_eq!(cut_to("nnnnn mm nnnnnn", rect("nnnnn mm nnnnnn")), 15, "no pair kerns: whole");
        assert_eq!(font.list_mode_label(&[], 96), []);
        // LVM_SETCOLUMNWIDTH: as wide as it likes, the same; narrower,
        // cut to the room.
        let fitted = cut_to("AVATAR To office", rect("AVATAR To office"));
        assert_eq!(cut_to("AVATAR To office", 300), fitted);
        assert!(cut_to("AVATAR To office", 100) < fitted);
        assert_eq!(cut_to("nnnnn mm nnnnnn", 300), 15);
        assert!(cut_to("nnnnn mm nnnnnn", 100) < 15);
    }

    /// #890: the list paints a list-mode label so in version 5 only: the
    /// item's text cut (`list_mode_label`) and TextOut's line; themed,
    /// DrawText's line of the whole text. A small-icon item's is
    /// DrawText's whole line in both (Windows: 127 pixels of ink).
    #[test]
    fn a_list_mode_items_label_is_cut_in_version_5_and_whole_in_version_6() {
        let ctx = ApiContext::default();
        let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"DejaVu Sans".to_vec() };
        let handle = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        let text = units("AVATAR To office");
        let drawn = |view: u32, themed: bool| {
            let font = ListFont::of_handle(&ctx, handle).drawn();
            let (font, label) = item_label(font, view, themed, &text, 140);
            (font.lines, String::from_utf16(&label).unwrap())
        };
        let cut = String::from_utf16(&ListFont::of_handle(&ctx, handle).list_mode_label(&text, 140)).unwrap();
        assert!(cut.ends_with("...") && cut.starts_with("AVATAR To o"), "{cut:?}");
        assert_eq!(drawn(LVS_LIST, false), (false, cut.clone()));
        assert_eq!(drawn(LVS_LIST, true), (true, "AVATAR To office".to_string()));
        // #921: version 6 cuts it too in a column narrower than it, as
        // DrawText's DT_END_ELLIPSIS does.
        let narrow = String::from_utf16(&item_label(ListFont::of_handle(&ctx, handle).drawn(), LVS_LIST, true, &text, 100).1).unwrap();
        assert!(narrow.starts_with("AVATAR ") && narrow.ends_with("...") && narrow.len() < cut.len(), "{narrow:?}");
        assert_eq!(drawn(LVS_SMALLICON, false), (true, "AVATAR To office".to_string()));
        assert_eq!(drawn(LVS_SMALLICON, true), (true, "AVATAR To office".to_string()));
        assert_eq!(drawn(LVS_ICON, false), (true, "AVATAR To office".to_string()));
    }

    /// #921 (Windows Server 2022 and 2025, windows-oracle run
    /// 50481418143 of scripts/windows-oracle/labels890.c, DejaVu Sans
    /// 16; its "narrow" lines kept as testdata/labels921-windows.txt): a
    /// list-mode label in a column set narrower than it, 84 to 112
    /// pixels, a text with kerning pairs and one without. Version 5
    /// draws TextOut's line of the longest start of the text that with
    /// "..." is, as GetTextExtentPoint32W measures it, the column less 4
    /// at most: "AVATAR ..." (84) in 88 to 96, "AVATAR T..." (93) in 97
    /// to 106, "AVATAR To..." (103) from 107. Version 6 draws what
    /// DrawText's DT_END_ELLIPSIS makes of the text in the column less
    /// 4: the longest start whose own line and the dots' 15 fit
    /// ("AVATAR T", 74, from a column of 93, though "AVATAR T..." is a
    /// line of 87: the T and the dot kern). The rules are held to the
    /// widths Windows printed, whatever OTW's own of the font are.
    #[test]
    fn a_list_mode_label_in_a_narrow_column_is_cut_as_windows_cuts_it() {
        const ORACLE: &str = include_str!("testdata/labels921-windows.txt");
        fn after(line: &str, key: &str) -> i32 {
            line.split_once(key).unwrap().1.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()
        }
        let (v5, v6) = ORACLE.split_once("comctl32 version 6:\n").unwrap();
        let line_of = |lines: &'static str, head: String| lines.lines().find(|l| l.starts_with(&head)).unwrap_or_else(|| panic!("{head}"));
        let dots = units("...");
        for text in ["AVATAR To office", "nnnnn mm nnnnnn"] {
            let all = units(text);
            let len = all.len();
            // Each cut ("the first `kept` and the dots"): its
            // GetTextExtentPoint32W width, TextOutW's and DrawTextW's ink.
            let cuts: Vec<(i32, i32, i32)> = (0..=len)
                .map(|kept| {
                    let measured = line_of(v5, format!("narrow cut \"{text}\" to {kept}: \""));
                    let drawn = line_of(v5, format!("narrow cut \"{text}\" to {kept}: DrawTextW"));
                    (after(measured, "GetTextExtentPoint32W "), after(measured, "TextOutW: ink "), after(drawn, "DrawTextW: ink "))
                })
                .collect();
            let dots_width = cuts[0].0;
            assert_eq!(dots_width, 15);
            let line = after(line_of(v5, format!("narrow cut \"{text}\" to {len}: \"")), "DT_CALCRECT ");
            let cut_to = |kept: usize| [&all[..kept], &dots[..]].concat();
            // Version 5: TextOut's widths.
            let extent = |t: &[u16]| if t == &dots[..] { dots_width } else if t.len() == len { cuts[len].0 } else { cuts[t.len()].0 - dots_width };
            for column in 84..=112 {
                let ink = after(line_of(v5, format!("narrow column {column} of \"{text}\": ink ")), ": ink ");
                let kept = (0..len).find(|&kept| cuts[kept].1 == ink).unwrap_or_else(|| panic!("{text:?} in {column}: ink {ink}"));
                assert_eq!(list_mode_cut(&all, line, column, extent), cut_to(kept), "version 5, {text:?} in {column}: Windows kept {kept}");
            }
            // Version 6: the width of each start of the text in DrawText's
            // line is what DrawText's own ellipsis shows it to be, the
            // first width it is kept in less the dots.
            let mut starts: Vec<Option<i32>> = vec![None; len + 1];
            let mut before = None;
            for width in 60..=140 {
                let made = line_of(v5, format!("narrow DrawTextW(DT_END_ELLIPSIS) of \"{text}\" into {width}: \""));
                let made = made.split_once(&format!("into {width}: \"")).unwrap().1.split_once("\": ink").unwrap().0;
                let kept = if made == text { len } else { made.len() - 3 };
                if before.is_some_and(|b| b != kept) {
                    starts[kept] = Some(if kept == len { width } else { width - dots_width });
                }
                before = Some(kept);
            }
            // (A text wider than the 140 tried is never whole.)
            if line <= 140 {
                assert_eq!(starts[len], Some(line), "the whole text from DT_CALCRECT's width on");
            }
            starts[len] = Some(line);
            let width = |t: &[u16]| if t == &dots[..] { dots_width } else { starts[t.len()].unwrap_or(i32::MAX / 2) };
            for column in 84..=112 {
                let ink = after(line_of(v6, format!("narrow column {column} of \"{text}\": ink ")), ": ink ");
                let kept = (0..len).find(|&kept| cuts[kept].2 == ink).unwrap_or_else(|| panic!("{text:?} in {column}: ink {ink}"));
                assert_eq!(ellipsize(&all, column - LIST_LABEL_MARGINS, width), cut_to(kept), "version 6, {text:?} in {column}: Windows kept {kept}");
            }
        }
        // What the issue asked: in a column of 100 version 5 drew
        // "AVATAR T..." (93 wide) and not "AVATAR To..." (103).
        assert!(v5.contains("narrow column 100 of \"AVATAR To office\": ink 91 wide") && v5.contains("narrow cut \"AVATAR To office\" to 8: \"AVATAR T...\" GetTextExtentPoint32W 93, DT_CALCRECT 87, TextOutW: ink 91 wide"));
        assert!(v6.contains("narrow column 100 of \"AVATAR To office\": ink 94 wide") && v5.contains("narrow cut \"AVATAR To office\" to 9: DrawTextW: ink 94 wide"));
    }

    /// #609: painting a list asks its parent NM_CUSTOMDRAW with an
    /// NMLVCUSTOMDRAW: the whole (CDDS_PREPAINT, the client); answered
    /// CDRF_NOTIFYITEMDRAW, each row shown (CDDS_ITEMPREPAINT: its index,
    /// bounds, CDIS_SELECTED, lParam); answered CDRF_NOTIFYSUBITEMDRAW,
    /// each of its cells in the header's order (CDDS_SUBITEM, iSubItem,
    /// the cell); CDRF_NOTIFYPOSTPAINT after each and the whole; a row
    /// skipped (CDRF_SKIPDEFAULT) gets no more; the whole skipped, no
    /// rows. Both layouts.
    #[test]
    fn a_list_asks_its_parent_to_custom_draw_its_rows() {
        use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDIS_SELECTED, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT};
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One", "Two"]);
            let (h, r) = (ListFont::of(&ctx, list).header_height(), row_height(&ctx, list));
            program.take_drawn();
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_eq!(program.take_drawn(), vec![lv_cd(CDDS_PREPAINT, 0, (0, 0, 300, 200), 0, 0, None)], "{ptr_size}: asked once, nothing more wanted");
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
            with_list(&ctx, list, |l| l.items.set_state(1, LVIS_SELECTED));
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_eq!(
                program.take_drawn(),
                vec![
                    lv_cd(CDDS_PREPAINT, 0, (0, 0, 300, 200), 0, 0, None),
                    lv_cd(CDDS_ITEMPREPAINT, 0, (0, h, 160, h + r), 0, 0x50, None),
                    lv_cd(CDDS_ITEMPREPAINT, 1, (0, h + r, 160, h + 2 * r), CDIS_SELECTED, 0x51, None),
                    lv_cd(CDDS_POSTPAINT, 0, (0, 0, 300, 200), 0, 0, None),
                ],
                "{ptr_size}"
            );
            // Each cell, in the header's order: Size first.
            let array = 0x7_4100;
            let _ = program.write_u32(array, 1);
            let _ = program.write_u32(array + 4, 0);
            listview_proc(&ctx, &mut program, list, 0x103A, 2, array);
            program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYSUBITEMDRAW | CDRF_NOTIFYPOSTPAINT);
            program.draw_answers.insert(CDDS_ITEMPREPAINT | CDDS_SUBITEM, CDRF_NOTIFYPOSTPAINT);
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            let sub = CDDS_ITEMPREPAINT | CDDS_SUBITEM;
            let sub_post = CDDS_ITEMPOSTPAINT | CDDS_SUBITEM;
            let seen = program.take_drawn();
            assert_eq!(
                seen[..7].to_vec(),
                vec![
                    lv_cd(CDDS_PREPAINT, 0, (0, 0, 300, 200), 0, 0, None),
                    lv_cd(CDDS_ITEMPREPAINT, 0, (0, h, 160, h + r), 0, 0x50, None),
                    lv_cd(sub, 0, (0, h, 60, h + r), 0, 0x50, Some(1)),
                    lv_cd(sub_post, 0, (0, h, 60, h + r), 0, 0x50, Some(1)),
                    lv_cd(sub, 0, (60, h, 160, h + r), 0, 0x50, Some(0)),
                    lv_cd(sub_post, 0, (60, h, 160, h + r), 0, 0x50, Some(0)),
                    lv_cd(CDDS_ITEMPOSTPAINT, 0, (0, h, 160, h + r), 0, 0x50, None),
                ],
                "{ptr_size}"
            );
            assert_eq!(seen.len(), 14, "{seen:?}");
            // A row skipped: nothing more of it; a cell skipped: no
            // post-paint of it.
            program.draw_skips = vec![(CDDS_ITEMPREPAINT, 0, 0), (sub, 1, 1)];
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            let stages: Vec<(i32, i32)> = program.take_drawn().iter().map(|s| (s.1, s.2)).collect();
            let (sub, sub_post, item, item_post) = (sub as i32, sub_post as i32, CDDS_ITEMPREPAINT as i32, CDDS_ITEMPOSTPAINT as i32);
            assert_eq!(stages, vec![(CDDS_PREPAINT as i32, 0), (item, 0), (item, 1), (sub, 1), (sub, 1), (sub_post, 1), (item_post, 1), (CDDS_POSTPAINT as i32, 0)], "{ptr_size}");
            // The whole skipped: no rows.
            program.draw_skips = vec![(CDDS_PREPAINT, 0, 0)];
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_eq!(program.take_drawn().len(), 2, "PREPAINT and POSTPAINT only");
        }
    }

    /// #609: the cells are drawn in the colours the parent leaves in the
    /// NMLVCUSTOMDRAW (clrTextBk filling the cell, clrText the text),
    /// which stay for the row's next cells, as on Windows, and are the
    /// list's again (LVM_SETTEXTCOLOR) for the next row; a cell skipped
    /// (CDRF_SKIPDEFAULT, WinForms' DrawSubItem) is not drawn: what the
    /// parent drew there stays. Both layouts.
    #[test]
    fn custom_drawn_cells_take_the_parents_colours() {
        use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
        let sub = CDDS_ITEMPREPAINT | CDDS_SUBITEM;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60), ("Kind", 60)], &["One", "Two"]);
            for (row, texts) in [["One", "12", "Text"], ["Two", "34", "Image"]].iter().enumerate() {
                with_list(&ctx, list, |l| {
                    let mut item = l.items.get(row).unwrap();
                    for (index, text) in texts.iter().enumerate() {
                        item.set_text(index, Some(units(text)));
                    }
                    *l.items.kept_mut(row).unwrap() = item;
                });
            }
            let (h, r) = (ListFont::of(&ctx, list).header_height(), row_height(&ctx, list));
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
            program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYSUBITEMDRAW);
            // Row 0's Size cell on yellow (COLORREF 0x00FFFF), its text red.
            program.draw_colours.insert((sub, 1), (0x0000FF, 0x00FFFF));
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            let yellow = 0xFFFF00;
            assert_eq!(list_pixel(&ctx, list, 158, h + 1), yellow, "{ptr_size}: Size's cell");
            assert_eq!(list_pixel(&ctx, list, 218, h + 1), yellow, "Kind's too: the colours stay");
            assert_ne!(list_pixel(&ctx, list, 98, h + 1), yellow, "not Name's, before");
            let red_ink = |x0: i32, x1: i32, y: i32| (x0..x1).any(|x| (y..y + r).any(|y| list_pixel(&ctx, list, x, y) == 0xFF0000));
            assert!(red_ink(100, 160, h), "Size's text red");
            assert!(!red_ink(0, 100, h), "Name's not");
            // No colours given: the list's again.
            program.draw_colours.clear();
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_ne!(list_pixel(&ctx, list, 158, h + 1), yellow, "the list's colours again");
            // A cell the parent draws itself: left as it is.
            with_list(&ctx, list, |l| l.text_colour = Some(0x0000FF));
            program.draw_skips = vec![(sub, 0, 2), (sub, 1, 2)];
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert!(!red_ink(160, 220, h), "the skipped cell has no text");
            assert!(red_ink(100, 160, h + r), "the others in the list's text colour (LVM_SETTEXTCOLOR)");
        }
    }

    /// #609: LVM_SETTEXTCOLOR, LVM_SETTEXTBKCOLOR and LVM_SETBKCOLOR are
    /// kept (LVM_GET*: the text's CLR_DEFAULT until set) and start each
    /// row's NMLVCUSTOMDRAW; NMLVCUSTOMDRAW in Windows' layouts.
    #[test]
    fn a_lists_colours_are_kept_and_given_to_custom_drawing() {
        assert_eq!((NMLVCUSTOMDRAW.size(false), NMLVCUSTOMDRAW.size(true)), (104, 136));
        for (ptr_size, at) in [(4, [48, 52, 56, 84]), (8, [80, 84, 88, 116])] {
            let memory = crate::win32::nt6::testing::Sparse::new(ptr_size);
            let view = crate::win32::x64::View::new(&memory, &NMLVCUSTOMDRAW, 0);
            assert_eq!([NMLV_TEXT, NMLV_TEXTBK, NMLV_SUBITEM, NMLV_RCTEXT].map(|f| view.at(f)), at);
        }
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1023, 0, 0), CLR_DEFAULT);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1025, 0, 0), CLR_DEFAULT);
            for (set, get, value) in [(0x1024, 0x1023, 0x123456), (0x1026, 0x1025, CLR_NONE), (0x1001, 0x1000, 0x00FF00)] {
                assert_eq!(listview_proc(&ctx, &mut program, list, set, 0, value), 1);
                assert_eq!(listview_proc(&ctx, &mut program, list, get, 0, 0), value);
            }
            fill(&ctx, &mut program, list, &[("Name", 100)], &["One"]);
            let draw = ListDraw::begin(&ctx, &mut program, list, 0).unwrap();
            draw.reset(&mut program);
            assert_eq!(draw.colours(&mut program), (0x123456, CLR_NONE));
            draw.end(&ctx);
            // LVM_SETBKCOLOR's green fills the list.
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_eq!(list_pixel(&ctx, list, 250, 150), 0x00FF00, "{ptr_size}");
        }
    }

    /// #609: an icon view is custom-drawn item by item too (no subitems):
    /// each item's bounds; one skipped is not drawn.
    #[test]
    fn an_icon_view_is_custom_drawn_item_by_item() {
        use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_LIST);
            fill(&ctx, &mut program, list, &[], &["One", "Two"]);
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
            program.take_drawn();
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            let seen = program.take_drawn();
            let bounds: Vec<crate::win32::gfx::Rect> = (0..2)
                .map(|i| {
                    let _ = program.write_u32(0x7_5000, LVIR_BOUNDS);
                    assert_eq!(listview_proc(&ctx, &mut program, list, 0x100E, i, 0x7_5000), 1);
                    crate::win32::gdi::read_rect(&mut program, 0x7_5000).unwrap()
                })
                .collect();
            let expected: Vec<Seen> = core::iter::once(lv_cd(CDDS_PREPAINT, 0, (0, 0, 300, 200), 0, 0, None))
                .chain((0..2).map(|i| lv_cd(CDDS_ITEMPREPAINT, i, (bounds[i as usize].left, bounds[i as usize].top, bounds[i as usize].right, bounds[i as usize].bottom), 0, 0x50 + i as u32, None)))
                .collect();
            assert_eq!(seen, expected, "{ptr_size}");
        }
    }

    /// #620: a selected row is highlighted behind its label; with
    /// LVS_EX_FULLROWSELECT across the row, every cell in the highlight
    /// and its text in the highlight's text colour (WinForms'
    /// FullRowSelect); a parent clearing CDIS_SELECTED at
    /// CDDS_ITEMPREPAINT (or a subitem's) gets no highlight, as on
    /// Windows. Both layouts.
    #[test]
    fn a_full_row_select_list_highlights_the_whole_row() {
        use crate::win32::gdi::sys_color;
        use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One", "Two"]);
            with_list(&ctx, list, |l| {
                let mut item = l.items.get(1).unwrap();
                item.set_text(1, Some(units("34")));
                *l.items.kept_mut(1).unwrap() = item;
                l.items.set_state(1, LVIS_SELECTED);
            });
            ctx.shared.borrow_mut().gui.focus_hwnd = list;
            let (h, r) = (ListFont::of(&ctx, list).header_height(), row_height(&ctx, list));
            let (row0, row1) = (h + 1, h + r + 1);
            let highlight_ink = |x0: i32, x1: i32, y: i32| (x0..x1).any(|x| (y..y + r - 2).any(|y| list_pixel(&ctx, list, x, y) == sys_color(14)));
            // Without: the label's text only.
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_eq!(list_pixel(&ctx, list, 4, row1), sys_color(13), "{ptr_size}: the label");
            assert_ne!(list_pixel(&ctx, list, 95, row1), sys_color(13), "{ptr_size}: not past its text");
            assert_ne!(list_pixel(&ctx, list, 150, row1), sys_color(13), "nor the next cell");
            // With: the whole row, its texts in the highlight's colour.
            listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT);
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            for x in [4, 95, 101, 150, 158] {
                assert_eq!(list_pixel(&ctx, list, x, row1), sys_color(13), "{ptr_size}: ({x}) in the row");
            }
            assert!(highlight_ink(100, 160, h + r), "the subitem's text in the highlight's colour");
            assert_ne!(list_pixel(&ctx, list, 150, row0), sys_color(13), "not the row not selected");
            assert_ne!(list_pixel(&ctx, list, 200, row1), sys_color(13), "not past the columns");
            // Not focused: none, or the row in the button face with
            // LVS_SHOWSELALWAYS (WinForms' HideSelection false).
            ctx.shared.borrow_mut().gui.focus_hwnd = 0;
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_eq!(list_pixel(&ctx, list, 150, row1), sys_color(5), "{ptr_size}: unfocused");
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style |= LVS_SHOWSELALWAYS;
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_eq!(list_pixel(&ctx, list, 150, row1), sys_color(15), "{ptr_size}: LVS_SHOWSELALWAYS");
            ctx.shared.borrow_mut().gui.focus_hwnd = list;
            // Custom-drawn, CDIS_SELECTED cleared: the parent's colours.
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
            program.draw_states.insert(CDDS_ITEMPREPAINT, 0);
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            for x in [4, 95, 150] {
                assert_ne!(list_pixel(&ctx, list, x, row1), sys_color(13), "{ptr_size}: ({x}) not highlighted");
            }
            let window_ink = (100..160).any(|x| (h + r..h + 2 * r - 2).any(|y| list_pixel(&ctx, list, x, y) == sys_color(8)));
            assert!(window_ink, "the subitem's text in the window's text colour");
            // Cleared at the subitem stage: that cell and the ones after.
            program.draw_states.clear();
            program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYSUBITEMDRAW);
            program.draw_states.insert(CDDS_ITEMPREPAINT | CDDS_SUBITEM, 0);
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_ne!(list_pixel(&ctx, list, 150, row1), sys_color(13), "{ptr_size}: the subitem");
            // Told the selection still: highlighted as before.
            program.draw_states.clear();
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_eq!(list_pixel(&ctx, list, 150, row1), sys_color(13), "{ptr_size}: CDIS_SELECTED kept");
        }
    }

    /// #620: an icon view's item whose CDIS_SELECTED the parent clears
    /// is drawn unselected. Both layouts.
    #[test]
    fn an_icon_views_parent_may_clear_the_selection_it_draws() {
        use crate::win32::gdi::sys_color;
        use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_LIST);
            fill(&ctx, &mut program, list, &[], &["One"]);
            with_list(&ctx, list, |l| l.items.set_state(0, LVIS_SELECTED));
            ctx.shared.borrow_mut().gui.focus_hwnd = list;
            let _ = program.write_u32(0x7_5000, LVIR_LABEL);
            listview_proc(&ctx, &mut program, list, 0x100E, 0, 0x7_5000);
            let label = crate::win32::gdi::read_rect(&mut program, 0x7_5000).unwrap();
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_eq!(list_pixel(&ctx, list, label.left + 1, label.top + 1), sys_color(13), "{ptr_size}");
            program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
            program.draw_states.insert(CDDS_ITEMPREPAINT, 0);
            listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
            assert_ne!(list_pixel(&ctx, list, label.left + 1, label.top + 1), sys_color(13), "{ptr_size}");
        }
    }

    // ── The header's filter row and checkboxes (#608) ──

    const N_FILTERCHANGE: i32 = -312;
    const N_FILTERBTNCLICK: i32 = -313;
    const N_BEGINFILTEREDIT: i32 = -314;
    const N_ENDFILTEREDIT: i32 = -315;
    const N_ITEMSTATEICONCLICK: i32 = -316;

    /// A list's header (Name 100, Size 60) made the program's own, in
    /// `style` too, as high as it lays itself out.
    fn styled_header(ptr_size: u32, style: u32) -> (ApiContext, Program, u32, u32) {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
        let header = header_to_program(&ctx, list);
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= style;
        let height = crate::win32::header::layout_height(&ctx, header);
        user::set_window_pos(&ctx, &mut program, header, 0, 0, 0, 300, height, 0x4 | 0x10);
        program.take();
        (ctx, program, list, header)
    }

    fn hit_header(ctx: &ApiContext, program: &mut Program, header: u32, x: i32, y: i32) -> (u32, i32) {
        let info = 0x7_6000;
        let _ = program.write_u32(info, x as u32);
        let _ = program.write_u32(info + 4, y as u32);
        let item = send(ctx, program, header, 0x1206, 0, info) as i32;
        (program.read_u32(info + 8).unwrap(), item)
    }

    /// Dark pixels of `hwnd`'s client in a rectangle, as painted.
    fn dark_pixels(ctx: &ApiContext, hwnd: u32, r: crate::win32::gfx::Rect) -> usize {
        (r.left..r.right).flat_map(|x| (r.top..r.bottom).map(move |y| (x, y))).filter(|&(x, y)| (0..3).all(|i| list_pixel(ctx, hwnd, x, y) >> (8 * i) & 0xFF < 0x80)).count()
    }

    /// #608: HDS_FILTERBAR: the header lays itself out twice as high
    /// (HDM_LAYOUT), its titles over a row of filters; a hit test finds
    /// an item's filter and, at its cell's right, its button; a list's
    /// rows start under it. The row is drawn: each filter in a field, a
    /// funnel on its button. Both layouts.
    #[test]
    fn a_filter_row_lies_under_the_titles() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_FILTERBAR);
            let h = ListFont::of(&ctx, list).header_height();
            let (layout, pos, rect) = (0x7_3000, 0x7_3100, 0x7_3200);
            let _ = crate::win32::gdi::write_rect(&mut program, rect, crate::win32::gfx::Rect::new(0, 0, 300, 200));
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::CBT_CREATEWND, layout);
            view.set(&mut program, 0, rect);
            view.set(&mut program, 1, pos);
            assert_eq!(send(&ctx, &mut program, header, HDM_LAYOUT, 0, layout), 1);
            let wp = crate::win32::x64::View::new(&program, &crate::win32::x64::WINDOWPOS, pos);
            assert_eq!(wp.get32(&mut program, 5), 2 * h as u32, "{ptr_size}: twice as high");
            for (x, y, expected) in [(50, h + 3, (HHT_ONFILTER, 0)), (95, h + 3, (HHT_ONFILTERBUTTON, 0)), (130, h + 3, (HHT_ONFILTER, 1)), (150, 2 * h - 1, (HHT_ONFILTERBUTTON, 1)), (50, 3, (HHT_ONHEADER, 0)), (98, 3, (HHT_ONDIVIDER, 0)), (200, h + 3, (HHT_NOWHERE, -1))] {
                assert_eq!(hit_header(&ctx, &mut program, header, x, y), expected, "{ptr_size}: ({x}, {y})");
            }
            assert_eq!(header_height(&ctx, list), 2 * h, "the list's rows under it");
            let _ = program.write_u32(0x7_5000, LVIR_BOUNDS);
            listview_proc(&ctx, &mut program, list, 0x100E, 0, 0x7_5000);
            assert_eq!(crate::win32::gdi::read_rect(&mut program, 0x7_5000).unwrap().top, 2 * h);
            // Drawn: a filter's text in its field, the funnel.
            with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISSTRING, text: units("abc"), ..Filter::default() });
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            use crate::win32::gfx::Rect;
            assert!(dark_pixels(&ctx, header, Rect::new(4, h + 4, 84 - 4, 2 * h - 4)) > 5, "the filter's text");
            assert_eq!(dark_pixels(&ctx, header, Rect::new(104, h + 4, 160 - 16 - 4, 2 * h - 4)), 0, "an empty one");
            assert!(dark_pixels(&ctx, header, Rect::new(84 + 2, h + 2, 100 - 2, 2 * h - 2)) >= 10, "the funnel");
        }
    }

    /// #608: an item's filter (HDI_FILTER) is set and got as Windows
    /// keeps it: its type, and a string through HDTEXTFILTER (cut to
    /// cchTextMax), a number; none (HDFT_HASNOVALUE) until set.
    /// HDM_CLEARFILTER empties one or all (-1), keeping their types, and
    /// tells the parent once (N_FILTERCHANGE); HDM_SETFILTERCHANGETIMEOUT
    /// gives the old timeout (1000 ms at first). Both layouts.
    #[test]
    fn filters_are_set_got_and_cleared() {
        use crate::win32::header::*;
        use crate::win32::nt6::testing::wide;
        let hdtextfilter = crate::win32::x64::Layout::new(&[crate::win32::x64::F::P, crate::win32::x64::F::D]);
        assert_eq!((hdtextfilter.size(false), hdtextfilter.size(true)), (8, 16));
        for ptr_size in [4, 8] {
            let (ctx, mut program, _, header) = styled_header(ptr_size, HDS_FILTERBAR);
            let (item, filter, text) = (0x7_1000, 0x7_1100, 0x7_1200);
            let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
            let text_filter = crate::win32::x64::View::new(&program, &hdtextfilter, filter);
            let get = |program: &mut Program, index: u32, capacity: u32| -> (u32, String, i32) {
                for (field, value) in [(0, HDI_FILTER), (9, 0), (10, filter)] {
                    hditem.set(program, field, value);
                }
                text_filter.set(program, 0, text);
                text_filter.set(program, 1, capacity);
                program.write_bytes(text, &[0u8; 64]).unwrap();
                assert_eq!(send(&ctx, program, header, HDM_GETITEMW, index, item), 1);
                let number = program.read_u32(filter).unwrap() as i32;
                (hditem.get32(program, 9), crate::win32::nt6::read_text(program, text, true), number)
            };
            assert_eq!(get(&mut program, 0, 32).0, HDFT_ISSTRING | HDFT_HASNOVALUE, "{ptr_size}: none yet");
            // A string.
            program.write_bytes(0x7_1300, &wide("Report")).unwrap();
            for (field, value) in [(0, HDI_FILTER), (9, HDFT_ISSTRING), (10, filter)] {
                hditem.set(&mut program, field, value);
            }
            text_filter.set(&mut program, 0, 0x7_1300);
            text_filter.set(&mut program, 1, 32);
            assert_eq!(send(&ctx, &mut program, header, HDM_SETITEMW, 0, item), 1);
            let (kind, value, _) = get(&mut program, 0, 32);
            assert_eq!((kind, value.as_str()), (HDFT_ISSTRING, "Report"), "{ptr_size}");
            assert_eq!(get(&mut program, 0, 4).1, "Rep", "cut to cchTextMax");
            // A number.
            let _ = program.write_u32(filter, 42);
            for (field, value) in [(0, HDI_FILTER), (9, HDFT_ISNUMBER), (10, filter)] {
                hditem.set(&mut program, field, value);
            }
            assert_eq!(send(&ctx, &mut program, header, HDM_SETITEMW, 1, item), 1);
            let _ = program.write_u32(filter, 0);
            let (kind, _, number) = get(&mut program, 1, 32);
            assert_eq!((kind, number), (HDFT_ISNUMBER, 42), "{ptr_size}");
            program.take();
            // Cleared: one, then all, the parent told once each.
            assert_eq!(send(&ctx, &mut program, header, HDM_CLEARFILTER, 0, 0), 1);
            assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None)]);
            assert_eq!(get(&mut program, 0, 32).0, HDFT_ISSTRING | HDFT_HASNOVALUE);
            assert_eq!(get(&mut program, 1, 32).0, HDFT_ISNUMBER, "the other kept");
            assert_eq!(send(&ctx, &mut program, header, HDM_CLEARFILTER, u32::MAX, 0), 1);
            assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, -1, -1, None)]);
            assert_eq!(get(&mut program, 1, 32).0, HDFT_ISNUMBER | HDFT_HASNOVALUE, "its type kept");
            assert_eq!(send(&ctx, &mut program, header, HDM_CLEARFILTER, 5, 0), 0, "no such item");
            assert_eq!(send(&ctx, &mut program, header, HDM_SETFILTERCHANGETIMEOUT, 0, 500), 1000);
            assert_eq!(send(&ctx, &mut program, header, HDM_SETFILTERCHANGETIMEOUT, 0, 300), 500);
        }
    }

    /// #619: HDM_SETFILTERCHANGETIMEOUT and HDM_EDITFILTER answer as
    /// Windows does in Wine's tests (dlls/comctl32/tests/header.c,
    /// test_hdm_filterMessages, on a header without HDS_FILTERBAR): the
    /// old timeout (1000 at first; 0 changes nothing, -100 is kept),
    /// not the filter's index MSDN gives; HDM_CLEARFILTER and
    /// HDM_EDITFILTER TRUE. Both layouts.
    #[test]
    fn filter_messages_answer_as_windows_does() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, _, header) = styled_header(ptr_size, 0);
            let set = |program: &mut Program, wparam: u32, timeout: i32| send(&ctx, program, header, HDM_SETFILTERCHANGETIMEOUT, wparam, timeout as u32) as i32;
            assert_eq!(set(&mut program, 0, 0), 1000, "{ptr_size}");
            assert_eq!(set(&mut program, 0, 0), 1000, "0 changes nothing");
            assert_eq!(set(&mut program, 0, -100), 1000);
            assert_eq!(set(&mut program, 1, 100), -100, "a negative one kept");
            assert_eq!(set(&mut program, 1, -100), 100);
            assert_eq!(set(&mut program, 1, 100), -100);
            assert_eq!(send(&ctx, &mut program, header, HDM_CLEARFILTER, 0, 1), 1);
            assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 1, 0), 1, "{ptr_size}");
            let edit = with_header(&ctx, header, |hd| hd.filter_edit).expect("an edit").hwnd;
            assert_eq!(ctx.shared.borrow().gui.window(edit).map(|w| w.parent), Some(header), "the header's child");
        }
    }

    const N_ITEMKEYDOWN: i32 = -317;
    const N_DROPDOWN: i32 = -318;
    const N_OVERFLOWCLICK: i32 = -319;

    /// #619: an HDF_SPLITBUTTON item has a drop-down part at its right
    /// (HDM_GETITEMDROPDOWNRECT, in the header's parent's coordinates;
    /// FALSE for another item); a hit test finds it (HHT_ONDROPDOWN, its
    /// divider a few pixels at the right still); a click on it is
    /// N_DROPDOWN, no title click; it is drawn while the pointer is over
    /// the item, and not once it leaves (WM_MOUSELEAVE). Both layouts.
    #[test]
    fn a_split_items_drop_down_part_is_clicked() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_BUTTONS);
            let h = ListFont::of(&ctx, list).header_height();
            with_header(&ctx, header, |hd| hd.items[1].fmt |= HDF_SPLITBUTTON);
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().x = 7;
            let rect = 0x7_3300;
            assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMDROPDOWNRECT, 1, rect), 1, "{ptr_size}");
            assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(crate::win32::gfx::Rect::new(144 + 7, 0, 160 + 7, h)));
            assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMDROPDOWNRECT, 0, rect), 0, "not a split one");
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().x = 0;
            assert_eq!(hit_header(&ctx, &mut program, header, 150, 3), (HHT_ONDROPDOWN, 1), "{ptr_size}");
            assert_eq!(hit_header(&ctx, &mut program, header, 158, 3), (HHT_ONDIVIDER, 1), "its divider");
            assert_eq!(hit_header(&ctx, &mut program, header, 120, 3), (HHT_ONHEADER, 1));
            assert_eq!(hit_header(&ctx, &mut program, header, 94, 3), (HHT_ONDIVIDER, 0), "another's divider");
            send(&ctx, &mut program, header, 0x0201, 0, at(150, 3));
            send(&ctx, &mut program, header, 0x0202, 0, at(150, 3));
            assert_eq!(program.take(), vec![Seen(N_DROPDOWN, 1, -1, None)], "{ptr_size}");
            // Drawn while hot.
            use crate::win32::gfx::Rect;
            let arrow = Rect::new(147, 3, 159, h - 3);
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(dark_pixels(&ctx, header, arrow), 0, "{ptr_size}: not hot");
            send(&ctx, &mut program, header, 0x0200, 0, at(120, 3));
            assert_eq!(ctx.shared.borrow().gui.mouse_leave, header, "told when the pointer leaves");
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert!(dark_pixels(&ctx, header, arrow) >= 6, "{ptr_size}: the arrow");
            send(&ctx, &mut program, header, 0x02A3, 0, 0);
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(dark_pixels(&ctx, header, arrow), 0, "{ptr_size}: gone");
        }
    }

    /// #619: HDS_OVERFLOW: when the items do not fit, an overflow button
    /// at the header's right (HDM_GETOVERFLOWRECT, in screen
    /// coordinates; FALSE while they fit); a hit test finds it
    /// (HHT_ONOVERFLOW) and a click is N_OVERFLOWCLICK with the first
    /// item not shown whole. Drawn with a chevron. Both layouts.
    #[test]
    fn the_overflow_button_shows_what_does_not_fit() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_OVERFLOW);
            let h = ListFont::of(&ctx, list).header_height();
            let rect = 0x7_3300;
            assert_eq!(send(&ctx, &mut program, header, HDM_GETOVERFLOWRECT, 0, rect), 0, "{ptr_size}: they fit");
            user::set_window_pos(&ctx, &mut program, header, 0, 0, 0, 120, h, 0x4 | 0x10);
            program.take();
            assert_eq!(send(&ctx, &mut program, header, HDM_GETOVERFLOWRECT, 0, rect), 1, "{ptr_size}");
            let (ox, oy) = user::client_screen_origin(&ctx.shared.borrow().gui, header);
            assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(crate::win32::gfx::Rect::new(104 + ox, oy, 120 + ox, h + oy)));
            assert_eq!(hit_header(&ctx, &mut program, header, 110, 3), (HHT_ONOVERFLOW, -1), "{ptr_size}");
            send(&ctx, &mut program, header, 0x0201, 0, at(110, 3));
            assert_eq!(program.take(), vec![Seen(N_OVERFLOWCLICK, 1, -1, None)], "{ptr_size}");
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert!(dark_pixels(&ctx, header, crate::win32::gfx::Rect::new(106, 3, 118, h - 3)) >= 10, "{ptr_size}: the chevron");
            // Without the style: the item there.
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style &= !HDS_OVERFLOW;
            assert_eq!(hit_header(&ctx, &mut program, header, 110, 3).1, 1);
            assert_eq!(send(&ctx, &mut program, header, HDM_GETOVERFLOWRECT, 0, rect), 0);
        }
    }

    /// #619: the header keeps a keyboard focus: HDM_GETFOCUSEDITEM (0 at
    /// first), HDM_SETFOCUSEDITEM (lParam; FALSE past the items), an
    /// item's HDIS_FOCUSED (HDI_STATE, got and set). A key with the focus
    /// is N_ITEMKEYDOWN (the focused item, the key in iButton); Left and
    /// Right move the focus, Space clicks its checkbox
    /// (N_ITEMSTATEICONCLICK). A dotted rectangle on the focused item
    /// while the header has the focus. Both layouts.
    #[test]
    fn the_header_keeps_a_keyboard_focus() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_CHECKBOXES);
            let h = ListFont::of(&ctx, list).header_height();
            assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 0, "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, header, HDM_SETFOCUSEDITEM, 0, 1), 1);
            assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 1);
            assert_eq!(send(&ctx, &mut program, header, HDM_SETFOCUSEDITEM, 0, 5), 0, "no such item");
            let item = 0x7_1000;
            let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
            let state = |program: &mut Program, index: u32| {
                hditem.set(program, 0, HDI_STATE);
                hditem.set(program, 11, 0);
                send(&ctx, program, header, HDM_GETITEMW, index, item);
                hditem.get32(program, 11)
            };
            assert_eq!((state(&mut program, 0), state(&mut program, 1)), (0, HDIS_FOCUSED), "{ptr_size}");
            hditem.set(&mut program, 0, HDI_STATE);
            hditem.set(&mut program, 11, HDIS_FOCUSED);
            assert_eq!(send(&ctx, &mut program, header, HDM_SETITEMW, 0, item), 1);
            assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 0, "set by HDIS_FOCUSED");
            program.take();
            // Keys.
            ctx.shared.borrow_mut().gui.focus_hwnd = header;
            send(&ctx, &mut program, header, 0x0100, 0x27, 0);
            assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 1, "{ptr_size}: Right");
            send(&ctx, &mut program, header, 0x0100, 0x25, 0);
            assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 0, "Left");
            send(&ctx, &mut program, header, 0x0100, 0x25, 0);
            assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 0, "the first still");
            assert_eq!(program.take(), vec![Seen(N_ITEMKEYDOWN, 0, 0x27, None), Seen(N_ITEMKEYDOWN, 1, 0x25, None), Seen(N_ITEMKEYDOWN, 0, 0x25, None)], "{ptr_size}");
            send(&ctx, &mut program, header, 0x0100, 0x20, 0);
            assert_eq!(program.take(), vec![Seen(N_ITEMKEYDOWN, 0, 0x20, None)], "no checkbox: nothing more");
            with_header(&ctx, header, |hd| hd.items[0].fmt |= HDF_CHECKBOX);
            send(&ctx, &mut program, header, 0x0100, 0x20, 0);
            assert_eq!(program.take(), vec![Seen(N_ITEMKEYDOWN, 0, 0x20, None), Seen(N_ITEMSTATEICONCLICK, 0, (HDF_STRING | HDF_CHECKBOX) as i32, None)], "{ptr_size}");
            // The focus rectangle, on the second item's left.
            with_header(&ctx, header, |hd| hd.items[0].fmt &= !HDF_CHECKBOX);
            send(&ctx, &mut program, header, HDM_SETFOCUSEDITEM, 0, 1);
            let line = crate::win32::gfx::Rect::new(103, 3, 104, h - 3);
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert!(dark_pixels(&ctx, header, line) >= 3, "{ptr_size}: the focus rectangle");
            ctx.shared.borrow_mut().gui.focus_hwnd = 0;
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(dark_pixels(&ctx, header, line), 0, "{ptr_size}: none without the focus");
        }
    }

    /// #608: a click on a filter edits it in place: an Edit over its cell
    /// with its value and the focus (N_BEGINFILTEREDIT). Typing starts
    /// the timeout, after which the filter changes (N_FILTERCHANGE);
    /// Enter keeps what was typed (N_FILTERCHANGE, N_ENDFILTEREDIT),
    /// Escape drops it; HDM_EDITFILTER edits one; a number's edit takes
    /// digits. Both layouts.
    #[test]
    fn a_filter_is_typed_in_place() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_FILTERBAR);
            let h = ListFont::of(&ctx, list).header_height();
            with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISSTRING, text: units("abc"), ..Filter::default() });
            send(&ctx, &mut program, header, 0x0201, 0, at(50, h + 3));
            let edit = with_header(&ctx, header, |hd| hd.filter_edit).expect("an edit").hwnd;
            let window = ctx.shared.borrow().gui.window(edit).cloned().unwrap();
            assert_eq!((window.class.as_str(), window.parent, window.text.as_slice()), ("Edit", header, &b"abc"[..]), "{ptr_size}");
            assert_eq!((window.x, window.y, window.width), (2, h + 2, 84 - 4), "over the cell, left of the button");
            assert_eq!(ctx.shared.borrow().gui.focus_hwnd, edit);
            assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None)]);
            // Typed: the timeout runs; when it is up the filter changes.
            type_into(&ctx, edit, "abcd");
            send(&ctx, &mut program, header, 0x0111, 0x300 << 16, edit);
            let timer = ctx.shared.borrow().gui.timers.iter().find(|t| t.hwnd == header).map(|t| (t.id, t.interval));
            assert_eq!(timer, Some((0x4846, 1000)));
            assert_eq!(program.take(), vec![]);
            header_proc(&ctx, &mut program, header, 0x0113, 0x4846, 0);
            assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None)]);
            assert_eq!(with_header(&ctx, header, |hd| hd.items[0].filter.text.clone()), &units("abcd")[..]);
            assert!(ctx.shared.borrow().gui.timers.iter().all(|t| t.hwnd != header));
            // Enter: what was typed kept.
            type_into(&ctx, edit, "xyz");
            send(&ctx, &mut program, edit, 0x0100, 0x0D, 0);
            assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
            assert!(ctx.shared.borrow().gui.window(edit).is_none(), "the edit gone");
            assert_eq!(with_header(&ctx, header, |hd| (hd.items[0].filter.text.clone(), hd.filter_edit)), (units("xyz"), None));
            // HDM_EDITFILTER; Escape drops what was typed.
            assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 1, 0), 1);
            let edit = with_header(&ctx, header, |hd| hd.filter_edit).unwrap().hwnd;
            type_into(&ctx, edit, "q");
            send(&ctx, &mut program, edit, 0x0100, 0x1B, 0);
            assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 1, -1, None), Seen(N_ENDFILTEREDIT, 1, -1, None)]);
            assert_eq!(with_header(&ctx, header, |hd| hd.items[1].filter.has_no_value()), true);
            // A number: digits only, taken as one.
            with_header(&ctx, header, |hd| hd.items[1].filter = Filter { kind: HDFT_ISNUMBER | HDFT_HASNOVALUE, ..Filter::default() });
            send(&ctx, &mut program, header, 0x0201, 0, at(130, h + 3));
            let edit = with_header(&ctx, header, |hd| hd.filter_edit).unwrap().hwnd;
            assert_eq!(ctx.shared.borrow().gui.window(edit).unwrap().style & 0x2000, 0x2000, "ES_NUMBER");
            type_into(&ctx, edit, "12");
            send(&ctx, &mut program, edit, 0x0100, 0x0D, 0);
            assert_eq!(with_header(&ctx, header, |hd| (hd.items[1].filter.kind, hd.items[1].filter.number)), (HDFT_ISNUMBER, 12), "{ptr_size}");
            // Without HDS_FILTERBAR Windows edits it all the same
            // (#619): TRUE.
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style &= !HDS_FILTERBAR;
            program.take();
            assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 0, 0), 1, "{ptr_size}");
            assert!(with_header(&ctx, header, |hd| hd.filter_edit).is_some());
            assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 9, 1), 0, "no such item");
        }
    }

    /// #608: a click on a filter's button is N_FILTERBTNCLICK (the
    /// item and the button's rectangle); answered TRUE, the filter
    /// changed (N_FILTERCHANGE). Both layouts.
    #[test]
    fn a_filter_button_click_may_change_the_filter() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_FILTERBAR);
            let h = ListFont::of(&ctx, list).header_height();
            send(&ctx, &mut program, header, 0x0201, 0, at(95, h + 3));
            assert_eq!(program.take(), vec![Seen(N_FILTERBTNCLICK, 0, 84, Some(format!("84 {h} 100 {}", 2 * h)))], "{ptr_size}");
            program.answers.insert(N_FILTERBTNCLICK, 1);
            send(&ctx, &mut program, header, 0x0201, 0, at(150, h + 3));
            assert_eq!(program.take(), vec![Seen(N_FILTERBTNCLICK, 1, 144, Some(format!("144 {h} 160 {}", 2 * h))), Seen(N_FILTERCHANGE, 1, -1, None)]);
        }
    }

    /// #608: HDS_CHECKBOXES: an HDF_CHECKBOX item shows a checkbox before
    /// its title (ticked with HDF_CHECKED); a hit test finds it
    /// (HHT_ONITEMSTATEICON) and a click on it is N_ITEMSTATEICONCLICK
    /// with the item's format, no click on the title; the header ticks
    /// nothing itself (the parent does, HDM_SETITEM). A list keeps its
    /// header's (#636). Both layouts.
    #[test]
    fn a_header_checkbox_click_tells_the_parent() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_CHECKBOXES);
            let h = ListFont::of(&ctx, list).header_height();
            with_header(&ctx, header, |hd| hd.items[0].fmt |= HDF_CHECKBOX | HDF_CHECKED);
            let check = checkbox_rect(crate::win32::gfx::Rect::new(0, 0, 100, h));
            let (cx, cy) = (check.left + 6, check.top + 6);
            assert_eq!(hit_header(&ctx, &mut program, header, cx, cy), (HHT_ONITEMSTATEICON, 0), "{ptr_size}");
            assert_eq!(hit_header(&ctx, &mut program, header, 130, cy), (HHT_ONHEADER, 1), "no checkbox there");
            let fmt = with_header(&ctx, header, |hd| hd.items[0].fmt);
            send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
            send(&ctx, &mut program, header, 0x0202, 0, at(cx, cy));
            assert_eq!(program.take(), vec![Seen(N_ITEMSTATEICONCLICK, 0, fmt as i32, None)], "{ptr_size}");
            assert_eq!(with_header(&ctx, header, |hd| hd.items[0].fmt), fmt, "the parent ticks it");
            // Drawn: the tick when HDF_CHECKED, none without.
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            let inside = crate::win32::gfx::Rect::new(check.left + 2, check.top + 2, check.right - 2, check.bottom - 2);
            assert!(dark_pixels(&ctx, header, inside) >= 10, "ticked");
            with_header(&ctx, header, |hd| hd.items[0].fmt &= !HDF_CHECKED);
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(dark_pixels(&ctx, header, inside), 0, "not ticked");
            // Without HDS_CHECKBOXES: a title.
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style &= !HDS_CHECKBOXES;
            assert_eq!(hit_header(&ctx, &mut program, header, cx, cy), (HHT_ONHEADER, 0));
            // Through a list: kept by the list (#636; it ticks its rows,
            // a_lists_header_checkbox_ticks_every_row).
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100)], &[]);
            let header = header_of(&ctx, list);
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= HDS_CHECKBOXES;
            with_header(&ctx, header, |hd| hd.items[0].fmt |= HDF_CHECKBOX);
            program.take();
            send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
            assert_eq!(program.take(), vec![], "{ptr_size}");
        }
    }

    /// #608: what a filter typed is taken as: a string's text (none when
    /// empty), a number's value (none when not one); a date stays.
    #[test]
    fn typed_filters_take_their_type() {
        use crate::win32::header::*;
        let string = Filter::default();
        assert_eq!(string.typed(&units("ab")).text, &units("ab")[..]);
        assert!(string.typed(&units("")).has_no_value());
        let number = Filter { kind: HDFT_ISNUMBER | HDFT_HASNOVALUE, ..Filter::default() };
        assert_eq!((number.typed(&units(" -7")).kind, number.typed(&units(" -7")).number), (HDFT_ISNUMBER, -7));
        assert_eq!(number.typed(&units("x")).kind, HDFT_ISNUMBER | HDFT_HASNOVALUE);
        assert_eq!(number.typed(&units("12")).shown(), &units("12")[..]);
        let date = Filter { kind: HDFT_ISDATE, date: [2026, 12, 4, 17, 0, 0, 0, 0], ..Filter::default() };
        assert_eq!(date.typed(&units("x")), date);
        assert_eq!(date.shown(), &units("2026-12-17")[..]);
        // #626: drawn in the locale's short date, as its picker shows it.
        assert_eq!(date.shown_in(&ApiContext::default()), &units("12/17/2026")[..]);
        assert_eq!(number.typed(&units("12")).shown_in(&ApiContext::default()), &units("12")[..]);
        assert_eq!(date.cleared().kind, HDFT_ISDATE | HDFT_HASNOVALUE);
        // #619: a date typed: a whole one (a Thursday), none when empty,
        // as it was while half typed or not a date.
        assert_eq!(date.typed(&units("2026-12-17")), date);
        assert_eq!(date.typed(&units("2027/1/5")).date, [2027, 1, 2, 5, 0, 0, 0, 0]);
        assert_eq!(date.typed(&units("2024-02-29")).date[2], 4);
        assert_eq!(date.typed(&units("2025-02-29")), date, "not a date");
        assert_eq!(date.typed(&units("2027-1")), date, "half typed");
        assert!(date.typed(&units("")).has_no_value());
    }

    // ── List view split-button columns and column overflow (#627) ──

    const LVN_COLUMNDROPDOWN_: i32 = -164;
    const LVN_COLUMNOVERFLOWCLICK_: i32 = -166;

    /// Columns Name 100 and Size 60, Size an LVCFMT_SPLITBUTTON one.
    fn split_columns(ctx: &ApiContext, program: &mut Program, list: u32) {
        use crate::win32::nt6::testing::wide;
        for (index, (title, width, fmt)) in [("Name", 100, 0), ("Size", 60, 0x0100_0000u32)].into_iter().enumerate() {
            let text = 0x6_0000 + 0x100 * index as u32;
            program.write_bytes(text, &wide(title)).unwrap();
            let column = 0x5_0000;
            let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVCOLUMN, column);
            for (field, value) in [(0, 0x7), (1, fmt), (2, width as u32), (3, text)] {
                view.set(program, field, value);
            }
            assert_eq!(listview_proc(ctx, program, list, 0x1061, index as u32, column), index as u32);
        }
    }

    /// #627: an LVCFMT_SPLITBUTTON column has the header's drop-down
    /// part (LVM_GETCOLUMNDROPDOWNRECT; FALSE for another column); a
    /// click on it is the list's LVN_COLUMNDROPDOWN (iItem -1, the
    /// column in iSubItem), the header's HDN_DROPDOWN not handed on; the
    /// format reads back (LVM_GETCOLUMN). Both layouts.
    #[test]
    fn a_split_button_columns_drop_down_is_the_lists() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            split_columns(&ctx, &mut program, list);
            let header = header_of(&ctx, list);
            let h = ListFont::of(&ctx, list).header_height();
            let rect = 0x7_3300;
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x10A2, 1, rect), 1, "{ptr_size}");
            assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(crate::win32::gfx::Rect::new(144, 0, 160, h)));
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x10A2, 0, rect), 0, "{ptr_size}: not a split one");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x10A2, 1, 0), 0, "no RECT");
            let column = 0x5_0000;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
            view.set(&mut program, 0, 1);
            view.set(&mut program, 1, 0);
            listview_proc(&ctx, &mut program, list, 0x105F, 1, column);
            assert_eq!(view.get32(&mut program, 1) & 0x0100_0000, 0x0100_0000, "{ptr_size}: LVCFMT_SPLITBUTTON kept");
            program.take();
            send(&ctx, &mut program, header, 0x0201, 0, at(150, 3));
            send(&ctx, &mut program, header, 0x0202, 0, at(150, 3));
            let seen: Vec<Seen> = program.take().into_iter().filter(|s| s.0 != -16).collect();
            assert_eq!(seen, vec![Seen(LVN_COLUMNDROPDOWN_, -1, 1, None)], "{ptr_size}");
        }
    }

    /// #627: LVM_GETFOCUSEDCOLUMN is the header's focused item while the
    /// header has the keyboard focus, else -1; a key there
    /// (HDN_ITEMKEYDOWN) stays with the list, as Windows' does (Wine's
    /// tests, listview.c test_header_notification2). Both layouts.
    #[test]
    fn the_focused_column_is_the_headers_and_its_keys_stay() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            split_columns(&ctx, &mut program, list);
            let header = header_of(&ctx, list);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x10BA, 0, 0), u32::MAX, "{ptr_size}: no focus");
            ctx.shared.borrow_mut().gui.focus_hwnd = header;
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x10BA, 0, 0), 0, "{ptr_size}");
            program.take();
            send(&ctx, &mut program, header, 0x0100, 0x27, 0);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x10BA, 0, 0), 1, "{ptr_size}: Right");
            assert_eq!(program.take(), vec![], "{ptr_size}: HDN_ITEMKEYDOWN not handed on");
        }
    }

    /// #627: LVS_EX_HEADERINALLVIEWS shows the header in the icon views
    /// too, the items under it; with LVS_EX_COLUMNOVERFLOW there it has
    /// the overflow button (HDS_OVERFLOW), whose click is the list's
    /// LVN_COLUMNOVERFLOWCLICK (the first column not shown whole in
    /// iSubItem). Report view and the styles cleared: none. Both layouts.
    #[test]
    fn columns_overflow_in_the_icon_views() {
        use crate::win32::header::HDS_OVERFLOW;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_ICON);
            fill(&ctx, &mut program, list, &[("Name", 200), ("Size", 200)], &["One"]);
            let header = header_of(&ctx, list);
            let shown = |ctx: &ApiContext| ctx.shared.borrow().gui.window(header).map(|w| (w.visible, w.style & HDS_OVERFLOW != 0));
            assert_eq!(shown(&ctx), Some((false, false)), "{ptr_size}: hidden in icon view");
            let first = |ctx: &ApiContext, program: &mut Program| item_rects(ctx, program, list, 0).unwrap().bounds.top;
            let top = first(&ctx, &mut program);
            const STYLES: u32 = LVS_EX_HEADERINALLVIEWS | LVS_EX_COLUMNOVERFLOW;
            listview_proc(&ctx, &mut program, list, 0x1036, STYLES, STYLES);
            assert_eq!(shown(&ctx), Some((true, true)), "{ptr_size}");
            let h = ListFont::of(&ctx, list).header_height();
            assert_eq!(first(&ctx, &mut program), top + h, "{ptr_size}: the items under the header");
            program.take();
            send(&ctx, &mut program, header, 0x0201, 0, at(290, 3));
            send(&ctx, &mut program, header, 0x0202, 0, at(290, 3));
            let seen: Vec<Seen> = program.take().into_iter().filter(|s| s.0 != -16).collect();
            assert_eq!(seen, vec![Seen(LVN_COLUMNOVERFLOWCLICK_, -1, 1, None)], "{ptr_size}");
            // Report view scrolls instead.
            let style = ctx.shared.borrow().gui.window(list).unwrap().style;
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style = style | LVS_REPORT;
            listview_proc(&ctx, &mut program, list, 0x1036, STYLES, STYLES);
            assert_eq!(shown(&ctx), Some((true, false)), "{ptr_size}: report view");
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style = style;
            listview_proc(&ctx, &mut program, list, 0x1036, STYLES, 0);
            assert_eq!(shown(&ctx), Some((false, false)), "{ptr_size}: cleared");
            assert_eq!(first(&ctx, &mut program), top);
        }
    }

    // ── The date and time picker and the month calendar (#626) ──

    use crate::win32::datetime::{
        DATETIMEPICKERINFO, DTM_CLOSEMONTHCAL, DTM_GETDATETIMEPICKERINFO, DTM_GETIDEALSIZE, DTM_GETMCCOLOR, DTM_GETMCFONT, DTM_GETMCSTYLE, DTM_GETMONTHCAL, DTM_GETRANGE, DTM_GETSYSTEMTIME, DTM_SETFORMATA, DTM_SETFORMATW, DTM_SETMCCOLOR, DTM_SETMCFONT, DTM_SETMCSTYLE, DTM_SETRANGE, DTM_SETSYSTEMTIME, DTS_APPCANPARSE, DTS_LONGDATEFORMAT, DTS_SHOWNONE, DTS_TIMEFORMAT, GDT_ERROR, GDT_NONE, GDT_VALID,
    };
    use crate::win32::monthcal::{
        month_cal_proc, GDTR_MAX, GDTR_MIN, GMR_DAYSTATE, GMR_VISIBLE, MCHITTESTINFO_V1_SIZE, MCHT_CALENDARDATE, MCHT_CALENDARDATEPREV, MCHT_CALENDARDAY, MCHT_TITLE, MCHT_TITLEBTNNEXT, MCHT_TITLEBTNPREV, MCHT_TODAYLINK, MCM_GETCALENDARBORDER, MCM_GETCALENDARCOUNT, MCM_GETCOLOR, MCM_GETCURSEL, MCM_GETFIRSTDAYOFWEEK, MCM_GETMAXSELCOUNT, MCM_GETMINREQRECT, MCM_GETMONTHDELTA, MCM_GETMONTHRANGE, MCM_GETSELRANGE, MCM_GETTODAY, MCM_HITTEST, MCM_SETCALENDARBORDER, MCM_SETCOLOR, MCM_SETCURSEL, MCM_SETDAYSTATE, MCM_SETFIRSTDAYOFWEEK, MCM_SETMAXSELCOUNT, MCM_SETMONTHDELTA, MCM_SETSELRANGE, MCM_SETTODAY, MCM_SIZERECTTOMIN, MCSC_TEXT, MCSC_TITLEBK, MCS_DAYSTATE, MCS_MULTISELECT, MCS_WEEKNUMBERS,
    };

    /// A SYSTEMTIME's date and day of the week: year, month, weekday, day.
    fn day4(program: &mut Program, va: u32) -> [u16; 4] {
        let st = get_st(program, va);
        [st[0], st[1], st[2], st[3]]
    }

    /// A control of `class` in the program's window.
    fn program_control(ptr_size: u32, class: &str, style: u32, size: (i32, i32)) -> (ApiContext, Program, u32) {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        user::destroy_window(&ctx, &mut program, list);
        let params = user::CreateParams { class: class.into(), style: 0x5000_0000 | style, parent: PARENT, x: 10, y: 20, width: size.0, height: size.1, ..Default::default() };
        let hwnd = user::create_window(&ctx, &mut program, params);
        assert_ne!(hwnd, 0);
        program.take();
        (ctx, program, hwnd)
    }

    const ST: u32 = 0x7_7000;

    fn put_st(program: &mut Program, va: u32, st: [u16; 8]) {
        crate::win32::monthcal::write_st(program, va, &st);
    }

    fn get_st(program: &mut Program, va: u32) -> [u16; 8] {
        crate::win32::monthcal::read_st(program, va).unwrap()
    }

    fn title(ctx: &ApiContext, hwnd: u32) -> String {
        ctx.shared.borrow().gui.window(hwnd).unwrap().title.clone()
    }

    fn change(date: &str, weekday: i32) -> Seen {
        Seen(-759, 0, weekday, Some(date.into()))
    }

    /// #626: DTM_SETSYSTEMTIME and DTM_GETSYSTEMTIME as Windows answers
    /// them (Wine's tests): a date or time that is not one fails and is
    /// not taken; a year out of those there are, or a date out of the
    /// range, is TRUE but not taken; the day of the week is counted;
    /// GDT_NONE without DTS_SHOWNONE fails; no notification. WM_GETTEXT
    /// reads the short date, WM_SETTEXT fails. Both layouts.
    #[test]
    fn a_picker_takes_valid_dates_alone() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
            let set = |program: &mut Program, flag: u32, st: [u16; 8]| {
                put_st(program, ST, st);
                send(&ctx, program, dtp, DTM_SETSYSTEMTIME, flag, ST)
            };
            let base = [2026, 12, 0, 17, 10, 20, 30, 400];
            assert_eq!(set(&mut program, GDT_VALID, base), 1, "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, 0x7_7100), GDT_VALID);
            assert_eq!(get_st(&mut program, 0x7_7100), [2026, 12, 4, 17, 10, 20, 30, 400], "{ptr_size}: a Thursday");
            assert_eq!(title(&ctx, dtp), "12/17/2026");
            for (what, bad) in [("month", [2026, 13, 0, 1, 0, 0, 0, 0]), ("day", [2026, 2, 0, 30, 0, 0, 0, 0]), ("hour", [2026, 1, 0, 1, 24, 0, 0, 0]), ("minute", [2026, 1, 0, 1, 0, 60, 0, 0]), ("ms", [2026, 1, 0, 1, 0, 0, 0, 1000])] {
                assert_eq!(set(&mut program, GDT_VALID, bad), 0, "{ptr_size}: {what}");
            }
            assert_eq!(set(&mut program, GDT_VALID, [0, 1, 0, 1, 0, 0, 0, 0]), 1, "{ptr_size}: year 0, TRUE");
            assert_eq!(set(&mut program, GDT_NONE, base), 0, "{ptr_size}: no DTS_SHOWNONE");
            send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, 0x7_7100);
            assert_eq!(get_st(&mut program, 0x7_7100)[..2], [2026, 12], "{ptr_size}: none taken");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, 0), GDT_ERROR);
            // WM_GETTEXT reads it; WM_SETTEXT is CB_ERR.
            assert_eq!(send(&ctx, &mut program, dtp, 0x000C, 0, 0), u32::MAX);
            assert_eq!(send(&ctx, &mut program, dtp, 0x000D, 32, 0x7_7200), 10);
            assert_eq!(program.read_bytes(0x7_7200, 11).unwrap(), b"12/17/2026\0");
            assert_eq!(program.take(), vec![], "{ptr_size}: no DTN_DATETIMECHANGE");
        }
    }

    /// #626: DTM_SETRANGE and DTM_GETRANGE: the limits given (flags
    /// back), none zeroed; a limit that is not a date fails; a minimum
    /// after the maximum swaps them; a date past them is TRUE but not
    /// taken, the date now kept within them. Both layouts.
    #[test]
    fn a_pickers_range_keeps_its_date() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
            let range = 0x7_7300;
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETRANGE, 0, range), 1, "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETRANGE, 0, range), 0);
            assert_eq!(program.read_bytes(range, 32).unwrap(), vec![0; 32]);
            put_st(&mut program, range, [2027, 1, 0, 1, 0, 0, 0, 0]);
            put_st(&mut program, range + 16, [2026, 1, 0, 1, 0, 0, 0, 0]);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETRANGE, GDTR_MIN | GDTR_MAX, range), 1);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETRANGE, 0, range), GDTR_MIN | GDTR_MAX);
            assert_eq!((get_st(&mut program, range)[0], get_st(&mut program, range + 16)[0]), (2026, 2027), "{ptr_size}: swapped");
            put_st(&mut program, ST, [2028, 3, 0, 1, 0, 0, 0, 0]);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST), 1, "{ptr_size}: past it, TRUE");
            assert_eq!(title(&ctx, dtp), "12/17/2026", "not taken");
            put_st(&mut program, range, [2027, 6, 0, 1, 0, 0, 0, 0]);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETRANGE, GDTR_MIN, range), 1);
            assert_eq!(title(&ctx, dtp), "6/1/2027", "{ptr_size}: kept within");
            put_st(&mut program, range, [2027, 13, 0, 1, 0, 0, 0, 0]);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETRANGE, GDTR_MIN, range), 0, "not a date");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETRANGE, 0, range), GDTR_MIN);
        }
    }

    /// #626: DTM_SETFORMAT's picture ('quoted' text, a 12-hour hour at
    /// midnight: Wine's "'hh' hh" is "hh 12"), NULL the style's again;
    /// DTS_LONGDATEFORMAT, DTS_TIMEFORMAT; the calendar's colours
    /// (DTM_SETMCCOLOR the old one; ~0 past MCSC_TRAILINGTEXT), font and
    /// style kept; no calendar until it drops down; DTM_GETIDEALSIZE.
    /// Both layouts.
    #[test]
    fn a_pickers_format_and_calendar_settings() {
        use crate::win32::nt6::testing::wide;
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
            program.write_bytes(0x7_7400, &wide("'hh' hh")).unwrap();
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETFORMATW, 0, 0x7_7400), 1);
            assert_eq!(title(&ctx, dtp), "hh 12", "{ptr_size}");
            program.write_bytes(0x7_7400, b"dd MMM yyyy\0").unwrap();
            send(&ctx, &mut program, dtp, DTM_SETFORMATA, 0, 0x7_7400);
            assert_eq!(title(&ctx, dtp), "17 Dec 2026");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETFORMATW, 0, 0), 1);
            assert_eq!(title(&ctx, dtp), "12/17/2026", "{ptr_size}: the style's again");
            for (style, text) in [(DTS_LONGDATEFORMAT, "Thursday, December 17, 2026"), (DTS_TIMEFORMAT, "12:00:00 AM")] {
                let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", style, (200, 24));
                put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
                send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
                assert_eq!(title(&ctx, dtp), text, "{ptr_size}");
            }
            let text = crate::win32::gfx::rgb_to_colorref(crate::win32::gdi::sys_color(8));
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETMCCOLOR, MCSC_TEXT, 0xFF), text, "{ptr_size}: the old one");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMCCOLOR, MCSC_TEXT, 0), 0xFF);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETMCCOLOR, 6, 0xFF), u32::MAX);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMCFONT, 0, 0), 0);
            send(&ctx, &mut program, dtp, DTM_SETMCFONT, 0x1234, 0);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMCFONT, 0, 0), 0x1234);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETMCSTYLE, 0, MCS_WEEKNUMBERS), 0);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMCSTYLE, 0, 0), MCS_WEEKNUMBERS);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0), 0, "{ptr_size}: not dropped down");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETIDEALSIZE, 0, 0x7_7500), 1);
            let (cx, cy) = (program.read_u32(0x7_7500).unwrap() as i32, program.read_u32(0x7_7504).unwrap() as i32);
            assert!(cx > ListFont::of(&ctx, dtp).width(&units("12/17/2026")) + 17 && cy >= ListFont::of(&ctx, dtp).text_height(), "{ptr_size}: {cx} x {cy}");
            assert_eq!(program.take(), vec![]);
        }
    }

    /// #717: a picture's quoted text past the code page ("'Zażółć 漢字'
    /// yyyy-MM-dd", as WinForms' CustomFormat gives DTM_SETFORMATW) is
    /// the picker's text whole, the date after it; the A message's goes
    /// through the code page. Both layouts.
    #[test]
    fn a_pickers_quoted_text_past_the_code_page_is_its_text_whole() {
        use crate::win32::nt6::testing::wide;
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (300, 24));
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
            program.write_bytes(0x7_7400, &wide("'Zażółć 漢字' yyyy-MM-dd")).unwrap();
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETFORMATW, 0, 0x7_7400), 1);
            assert_eq!(title(&ctx, dtp), "Zażółć 漢字 2026-12-17", "{ptr_size}");
            // Its date is still the one field after the text: Up steps the year.
            send(&ctx, &mut program, dtp, 0x0007, 0, 0);
            send(&ctx, &mut program, dtp, 0x0100, 0x26, 0);
            assert_eq!(title(&ctx, dtp), "Zażółć 漢字 2027-12-17", "{ptr_size}");
            program.write_bytes(0x7_7400, b"'Caf\xe9' yyyy\0").unwrap();
            send(&ctx, &mut program, dtp, DTM_SETFORMATA, 0, 0x7_7400);
            assert_eq!(title(&ctx, dtp), "Café 2027", "{ptr_size}: the A message's in the code page");
        }
    }

    /// #626: the keyboard: the focus picks the first field (NM_SETFOCUS);
    /// Up and Down step it round, Right and Left pick the next and the one
    /// before (round), Home and End its lowest and highest; digits typed
    /// into a field take it and move on when no more can follow (a month
    /// "1" then "5": 15 is none, so 5); each change is
    /// DTN_DATETIMECHANGE; losing the focus is NM_KILLFOCUS. Both layouts.
    #[test]
    fn a_pickers_fields_are_edited_by_the_keyboard() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
            put_st(&mut program, ST, [2026, 12, 0, 17, 9, 0, 0, 0]);
            send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
            user::set_focus(&ctx, &mut program, dtp);
            assert_eq!(program.take(), vec![Seen(-7, 0, 0, None)], "{ptr_size}");
            let key = |program: &mut Program, vk: u32| send(&ctx, program, dtp, 0x0100, vk, 0);
            let char = |program: &mut Program, ch: char| send(&ctx, program, dtp, 0x0102, ch as u32, 0);
            key(&mut program, 0x26);
            assert_eq!(title(&ctx, dtp), "1/17/2026", "{ptr_size}: December up: January, round");
            key(&mut program, 0x27);
            key(&mut program, 0x28);
            assert_eq!(title(&ctx, dtp), "1/16/2026");
            key(&mut program, 0x23);
            assert_eq!(title(&ctx, dtp), "1/31/2026", "End: the month's last");
            key(&mut program, 0x24);
            key(&mut program, 0x27);
            key(&mut program, 0x26);
            assert_eq!(title(&ctx, dtp), "1/1/2027", "{ptr_size}: Home, then the year up");
            key(&mut program, 0x27);
            assert_eq!(program.take(), vec![change("2026-01-17", 6), change("2026-01-16", 5), change("2026-01-31", 6), change("2026-01-01", 4), change("2027-01-01", 5)], "{ptr_size}");
            // Typed: the month round to the first field again.
            for ch in ['1', '5', '0', '9', '2', '0', '2', '8'] {
                char(&mut program, ch);
            }
            assert_eq!(title(&ctx, dtp), "5/9/2028", "{ptr_size}");
            let seen = program.take();
            assert_eq!(seen.last(), Some(&change("2028-05-09", 2)), "{ptr_size}");
            user::set_focus(&ctx, &mut program, PARENT);
            assert_eq!(program.take(), vec![Seen(-8, 0, 0, None)], "{ptr_size}");
        }
    }

    /// #626, #635: a time's fields: a 12-hour hour keeps AM or PM, A and
    /// P set it; DTS_UPDOWN's up-down control (a msctls_updown32 child at
    /// the right, as high as the picker, DTM_GETDATETIMEPICKERINFO's
    /// hwndUD and rcButton) steps the field picked (the picker answers its
    /// UDN_DELTAPOS), and no calendar drops down (F4). The child follows
    /// WM_SIZE. Both layouts.
    #[test]
    fn a_time_picker_steps_with_its_up_down() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_TIMEFORMAT, (200, 24));
            put_st(&mut program, ST, [2026, 12, 0, 17, 23, 5, 0, 0]);
            send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
            assert_eq!(title(&ctx, dtp), "11:05:00 PM", "{ptr_size}");
            let info = 0x7_7600;
            let _ = program.write_u32(info, DATETIMEPICKERINFO.size(ptr_size == 8));
            send(&ctx, &mut program, dtp, DTM_GETDATETIMEPICKERINFO, 0, info);
            let ud = crate::win32::x64::View::new(&program, &DATETIMEPICKERINFO, info).get32(&mut program, 6);
            let window = ctx.shared.borrow().gui.window(ud).cloned().expect("an up-down");
            assert_eq!((window.class.as_str(), window.parent, window.x, window.y, window.width, window.height), ("msctls_updown32", dtp, 183, 0, 17, 24), "{ptr_size}");
            assert_eq!(crate::win32::gdi::read_rect(&mut program, info + 24), Some(crate::win32::gfx::Rect::new(183, 0, 200, 24)), "{ptr_size}: rcButton");
            // Its upper arrow (the picker taking the focus), its lower one.
            send(&ctx, &mut program, ud, 0x0201, 0, at(8, 3));
            send(&ctx, &mut program, ud, 0x0202, 0, at(8, 3));
            assert_eq!(title(&ctx, dtp), "12:05:00 PM", "{ptr_size}: PM kept");
            assert_eq!(ctx.shared.borrow().gui.focus_hwnd, dtp);
            for _ in 0..2 {
                send(&ctx, &mut program, ud, 0x0201, 0, at(8, 20));
                send(&ctx, &mut program, ud, 0x0202, 0, at(8, 20));
            }
            assert_eq!(title(&ctx, dtp), "10:05:00 PM");
            assert_eq!(send(&ctx, &mut program, ud, crate::win32::updown::UDM_GETPOS32, 0, 0), 0, "{ptr_size}: its own value never moves");
            user::set_window_pos(&ctx, &mut program, dtp, 0, 0, 0, 250, 30, 0x6);
            let place = ctx.shared.borrow().gui.window(ud).map(|w| (w.x, w.width, w.height));
            assert_eq!(place, Some((233, 17, 30)), "{ptr_size}: WM_SIZE");
            for _ in 0..3 {
                send(&ctx, &mut program, dtp, 0x0100, 0x27, 0);
            }
            send(&ctx, &mut program, dtp, 0x0102, 'a' as u32, 0);
            assert_eq!(title(&ctx, dtp), "10:05:00 AM", "{ptr_size}: A");
            send(&ctx, &mut program, dtp, 0x0100, 0x73, 0);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0), 0, "{ptr_size}: no calendar");
            assert!(!program.take().iter().any(|s| s.0 == -754));
        }
    }

    /// #634: SetWindowLong(GWL_STYLE) on a picker: DTS_SHOWNONE stays as
    /// created (Wine's test_dts_shownone); DTS_UPDOWN taken away destroys
    /// its up-down (the drop-down button again), given makes one. On a
    /// month calendar MCS_MULTISELECT and MCS_DAYSTATE stay as created
    /// (test_daystate, test_maxselday), MCS_WEEKNUMBERS lays it out
    /// again. Both layouts.
    #[test]
    fn a_pickers_and_a_calendars_styles_change_as_windows_lets_them() {
        use crate::win32::datetime::DTS_UPDOWN;
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_UPDOWN, (200, 24));
            let style = |ctx: &ApiContext| ctx.shared.borrow().gui.window(dtp).map(user::full_style).unwrap();
            let base = style(&ctx);
            user::set_style(&ctx, &mut program, dtp, -16, base | DTS_SHOWNONE);
            assert_eq!(style(&ctx) & DTS_SHOWNONE, 0, "{ptr_size}: DTS_SHOWNONE not given");
            let info = 0x7_7600;
            let _ = program.write_u32(info, DATETIMEPICKERINFO.size(ptr_size == 8));
            let ud = |program: &mut Program| {
                send(&ctx, program, dtp, DTM_GETDATETIMEPICKERINFO, 0, info);
                crate::win32::x64::View::new(program, &DATETIMEPICKERINFO, info).get32(program, 6)
            };
            let first = ud(&mut program);
            assert_ne!(first, 0, "{ptr_size}");
            user::set_style(&ctx, &mut program, dtp, -16, base & !DTS_UPDOWN);
            assert_eq!(ud(&mut program), 0, "{ptr_size}: no up-down");
            assert!(ctx.shared.borrow().gui.window(first).is_none(), "destroyed");
            user::set_style(&ctx, &mut program, dtp, -16, base);
            assert_ne!(ud(&mut program), 0, "{ptr_size}: one again");
            // Made with DTS_SHOWNONE: it cannot be taken away.
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_SHOWNONE, (200, 24));
            let shown = ctx.shared.borrow().gui.window(dtp).map(user::full_style).unwrap();
            user::set_style(&ctx, &mut program, dtp, -16, shown & !DTS_SHOWNONE);
            assert_eq!(ctx.shared.borrow().gui.window(dtp).map(user::full_style).unwrap() & DTS_SHOWNONE, DTS_SHOWNONE, "{ptr_size}");
            // The calendar.
            let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", MCS_DAYSTATE, (240, 170));
            let style = |ctx: &ApiContext| ctx.shared.borrow().gui.window(mc).map(user::full_style).unwrap();
            let base = style(&ctx);
            user::set_style(&ctx, &mut program, mc, -16, (base & !MCS_DAYSTATE) | MCS_MULTISELECT | MCS_WEEKNUMBERS);
            assert_eq!(style(&ctx) & (MCS_DAYSTATE | MCS_MULTISELECT | MCS_WEEKNUMBERS), MCS_DAYSTATE | MCS_WEEKNUMBERS, "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETMAXSELCOUNT, 5, 0), 0, "{ptr_size}: still one day");
            assert!(crate::win32::monthcal::geometry(&ctx, mc, None).weeks > 0, "week numbers");
        }
    }

    /// #626: DTS_SHOWNONE: GDT_NONE takes no date (DTM_GETSYSTEMTIME
    /// GDT_NONE); the check box (a click, Space) checks and unchecks it,
    /// told as DTN_DATETIMECHANGE GDT_VALID or GDT_NONE;
    /// DTM_GETDATETIMEPICKERINFO's stateCheck says it. Both layouts.
    #[test]
    fn a_pickers_check_box_says_whether_there_is_a_date() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_SHOWNONE, (200, 24));
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
            assert_eq!(send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, GDT_NONE, 0), 1, "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, ST), GDT_NONE);
            let info = 0x7_7600;
            let x64 = ptr_size == 8;
            let _ = program.write_u32(info, DATETIMEPICKERINFO.size(x64));
            let state = |program: &mut Program| {
                send(&ctx, program, dtp, DTM_GETDATETIMEPICKERINFO, 0, info);
                crate::win32::x64::View::new(program, &DATETIMEPICKERINFO, info).get32(program, 2)
            };
            assert_eq!(state(&mut program), 0, "{ptr_size}: unchecked");
            let check = crate::win32::gdi::read_rect(&mut program, info + 4).unwrap();
            program.take();
            send(&ctx, &mut program, dtp, 0x0201, 0, at(check.left + 5, check.top + 5));
            assert_eq!(state(&mut program), 0x10, "{ptr_size}: STATE_SYSTEM_CHECKED");
            send(&ctx, &mut program, dtp, 0x0100, 0x20, 0);
            let seen: Vec<Seen> = program.take().into_iter().filter(|s| s.0 == -759).collect();
            assert_eq!(seen, vec![change("2026-12-17", 4), Seen(-759, 1, 0, None)], "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, ST), GDT_NONE);
        }
    }

    /// #626: the drop-down: its button (or F4) shows a popup
    /// SysMonthCal32 under the picker (DTM_GETMONTHCAL, DTN_DROPDOWN) on
    /// the date, with the mouse; a day clicked is the date
    /// (DTN_DATETIMECHANGE, its time kept), the calendar gone
    /// (DTN_CLOSEUP); a click outside closes it with no change; while it
    /// is down the arrows move its day and Enter picks it. Both layouts.
    #[test]
    fn a_pickers_calendar_drops_down() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
            put_st(&mut program, ST, [2026, 12, 0, 17, 9, 30, 0, 0]);
            send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
            user::set_focus(&ctx, &mut program, dtp);
            program.take();
            send(&ctx, &mut program, dtp, 0x0201, 0, at(195, 10));
            let mc = send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0);
            assert_ne!(mc, 0, "{ptr_size}");
            assert_eq!(program.take(), vec![Seen(-754, 0, 0, None)]);
            {
                let shared = ctx.shared.borrow();
                let window = shared.gui.window(mc).unwrap();
                assert_eq!((window.class.as_str(), window.style & 0x8080_0000, window.visible), ("SysMonthCal32", 0x8080_0000, true), "{ptr_size}");
                let (px, py) = user::window_screen_origin(&shared.gui, dtp);
                let picker = shared.gui.window(dtp).unwrap();
                let ((left, top, _, _), (_, client_height)) = (user::nc_insets(picker), user::client_size(picker));
                // (#918: 2 in from the client area's left, 1 under it.)
                assert_eq!((window.x, window.y), (px + left + 2, py + top + client_height + 1), "under the picker");
                assert_eq!(shared.gui.capture, mc, "it has the mouse");
            }
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST), 1);
            assert_eq!(day4(&mut program, ST), [2026, 12, 4, 17]);
            // Thursday, December 24th: the fourth week's fifth day.
            let cell = crate::win32::monthcal::geometry(&ctx, mc, None).day_cell(0, 3, 4);
            let (x, y) = (cell.left + cell.width() / 2, cell.top + cell.height() / 2);
            send(&ctx, &mut program, mc, 0x0201, 0, at(x, y));
            send(&ctx, &mut program, mc, 0x0202, 0, at(x, y));
            assert_eq!(program.take(), vec![change("2026-12-24", 4), Seen(-753, 0, 0, None)], "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0), 0);
            assert!(ctx.shared.borrow().gui.window(mc).is_none() && ctx.shared.borrow().gui.capture == 0, "{ptr_size}: gone");
            send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, ST);
            assert_eq!(get_st(&mut program, ST), [2026, 12, 4, 24, 9, 30, 0, 0], "{ptr_size}: the time kept");
            // Outside: closed, no change.
            send(&ctx, &mut program, dtp, 0x0100, 0x73, 0);
            let mc = send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0);
            send(&ctx, &mut program, mc, 0x0201, 0, at(-20, -5));
            assert_eq!(program.take(), vec![Seen(-754, 0, 0, None), Seen(-753, 0, 0, None)], "{ptr_size}");
            // Keys: Right a day on, Enter picks it.
            send(&ctx, &mut program, dtp, 0x0104, 0x28, 1 << 29);
            assert_ne!(send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0), 0, "{ptr_size}: Alt+Down");
            send(&ctx, &mut program, dtp, 0x0100, 0x27, 0);
            send(&ctx, &mut program, dtp, 0x0100, 0x0D, 0);
            assert_eq!(program.take(), vec![Seen(-754, 0, 0, None), change("2026-12-25", 5), Seen(-753, 0, 0, None)], "{ptr_size}");
            // DTM_CLOSEMONTHCAL.
            send(&ctx, &mut program, dtp, 0x0100, 0x73, 0);
            send(&ctx, &mut program, dtp, DTM_CLOSEMONTHCAL, 0, 0);
            assert_eq!(program.take(), vec![Seen(-754, 0, 0, None), Seen(-753, 0, 0, None)]);
        }
    }

    /// #626: X fields are the parent's: their width asked
    /// (DTN_FORMATQUERY), their text (DTN_FORMAT, in szDisplay), their
    /// keys (DTN_WMKEYDOWN, the date it leaves taken); DTS_APPCANPARSE:
    /// F2 opens an edit with the text, Enter hands it to the parent
    /// (DTN_USERSTRING), whose date is taken. Both layouts.
    #[test]
    fn a_pickers_callback_fields_and_typed_dates_are_the_parents() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_APPCANPARSE, (200, 24));
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
            program.write_bytes(0x7_7400, b"'Q 'XX\0").unwrap();
            program.take();
            send(&ctx, &mut program, dtp, DTM_SETFORMATA, 0, 0x7_7400);
            assert_eq!(title(&ctx, dtp), "Q <XX:2026>", "{ptr_size}");
            let seen = program.take();
            assert!(seen.iter().any(|s| matches!(s.0, -742 | -755) && s.3.as_deref() == Some("XX")), "{ptr_size}: {seen:?}");
            user::set_focus(&ctx, &mut program, dtp);
            program.take();
            send(&ctx, &mut program, dtp, 0x0100, 0x26, 0);
            assert_eq!(title(&ctx, dtp), "Q <XX:2027>", "{ptr_size}");
            let seen: Vec<Seen> = program.take().into_iter().filter(|s| matches!(s.0, -744 | -757 | -759)).collect();
            assert!(matches!(seen[0], Seen(-744 | -757, 0x26, ..)), "{ptr_size}: DTN_WMKEYDOWN with Up: {seen:?}");
            assert_eq!(seen.last(), Some(&change("2027-12-17", 5)));
            // F2.
            send(&ctx, &mut program, dtp, 0x0100, 0x71, 0);
            let edit = ctx.shared.borrow().gui.focus_hwnd;
            assert_eq!(ctx.shared.borrow().gui.window(edit).map(|w| (w.class.clone(), w.parent)), Some(("Edit".into(), dtp)), "{ptr_size}");
            ctx.shared.borrow_mut().gui.window_mut(edit).unwrap().text = b"next year".to_vec();
            program.take();
            send(&ctx, &mut program, edit, 0x0100, 0x0D, 0);
            let seen: Vec<Seen> = program.take().into_iter().filter(|s| matches!(s.0, -745 | -758 | -759)).collect();
            assert_eq!(seen.iter().map(|s| s.3.clone()).collect::<Vec<_>>(), vec![Some("next year".into()), Some("2028-12-17".into())], "{ptr_size}");
            assert!(ctx.shared.borrow().gui.window(edit).is_none());
            assert_eq!(ctx.shared.borrow().gui.focus_hwnd, dtp);
        }
    }

    /// #626: a month calendar's settings as Windows answers them (Wine's
    /// tests): the colours (the old one back, ~0 past MCSC_TRAILINGTEXT);
    /// MCM_SETCURSEL takes a date (its time kept, the day of the week
    /// counted), not a month 13 or the year 10000; MCM_SETTODAY is 0;
    /// the month delta (the months shown, MCM_SETMONTHDELTA the old one
    /// set); one day without MCS_MULTISELECT; the first day of the week
    /// (the locale's, LOWORD, and whether it was set); MCM_GETMONTHRANGE
    /// (the month shown, or with the other months' days and their
    /// months); MCM_GETMINREQRECT ten rows. Both layouts.
    #[test]
    fn a_month_calendars_settings() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
            let colour = |index| crate::win32::gfx::rgb_to_colorref(crate::win32::gdi::sys_color(index));
            let defaults: Vec<u32> = (0..6).map(|i| send(&ctx, &mut program, mc, MCM_GETCOLOR, i, 0)).collect();
            assert_eq!(defaults, vec![colour(5), colour(8), colour(2), colour(5), colour(5), colour(17)], "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETCOLOR, MCSC_TITLEBK, 0xFF), colour(2));
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETCOLOR, 6, 0), u32::MAX);
            put_st(&mut program, ST, [2000, 11, 0, 28, 10, 0, 0, 0]);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST), 1, "{ptr_size}");
            put_st(&mut program, ST, [0; 8]);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST), 1);
            assert_eq!(get_st(&mut program, ST), [2000, 11, 2, 28, 10, 0, 0, 0], "{ptr_size}: a Tuesday at ten");
            for bad in [[2000, 13, 0, 1, 0, 0, 0, 0], [10000, 1, 0, 1, 0, 0, 0, 0], [2000, 2, 0, 30, 0, 0, 0, 0]] {
                put_st(&mut program, ST, bad);
                assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST), 0, "{ptr_size}: {bad:?}");
            }
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, 0), 0, "NULL");
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETTODAY, 0, ST), 0);
            put_st(&mut program, ST, [0; 8]);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETTODAY, 0, ST), 1);
            assert_eq!(day4(&mut program, ST), [2026, 12, 0, 17], "{ptr_size}: as given");
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHDELTA, 0, 0), 1);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETMONTHDELTA, 2, 0), 0);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETMONTHDELTA, 3, 0), 2);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETMAXSELCOUNT, 0, 0), 1);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETMAXSELCOUNT, 5, 0), 0, "{ptr_size}: not MCS_MULTISELECT");
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETFIRSTDAYOFWEEK, 0, 0), 6, "{ptr_size}: Sunday, the locale's");
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETFIRSTDAYOFWEEK, 0, 0), 6);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETFIRSTDAYOFWEEK, 0, 0), 1 << 16);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETFIRSTDAYOFWEEK, 0, 7), 1 << 16);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETFIRSTDAYOFWEEK, 0, 0), 6 | 1 << 16, "past Sunday: Sunday");
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETFIRSTDAYOFWEEK, 0, u32::MAX), 6 | 1 << 16);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETFIRSTDAYOFWEEK, 0, 0), 6);
            let range = 0x7_7300;
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_VISIBLE, range), 1, "{ptr_size}");
            assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 11, 3, 1], [2000, 11, 4, 30]));
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_DAYSTATE, range), 3);
            assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 10, 0, 29], [2000, 12, 6, 9]), "{ptr_size}: six weeks");
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_VISIBLE, 0), 1, "a NULL array");
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETMINREQRECT, 0, range), 1);
            let g = crate::win32::monthcal::geometry(&ctx, mc, None);
            let row = ListFont::of(&ctx, mc).text_height();
            assert_eq!(crate::win32::gdi::read_rect(&mut program, range), Some(crate::win32::gfx::Rect::new(0, 0, 7 * g.cell.0, 10 * row)), "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETCALENDARCOUNT, 0, 0), 1);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SIZERECTTOMIN, 0, 0), 0);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETCALENDARBORDER, 1, 9), 0);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETCALENDARBORDER, 0, 0), 9);
            assert_eq!(program.take(), vec![], "{ptr_size}");
        }
    }

    /// #626: MCM_HITTEST: a size short of MCHITTESTINFO_V1_SIZE fails
    /// (~0); the title, its arrows, a day (with its date, a trailing one
    /// MCHT_CALENDARDATEPREV), a day's name, "Today:"; the Vista fields
    /// (the part's rectangle, row, column) for a full size. Both layouts.
    #[test]
    fn a_month_calendar_is_hit_tested() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
            put_st(&mut program, ST, [2000, 11, 0, 28, 0, 0, 0, 0]);
            send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
            let info = 0x7_7800;
            let hit = |program: &mut Program, size: u32, x: i32, y: i32| {
                let _ = program.write_bytes(info, &[0; 60]);
                let _ = program.write_u32(info, size);
                let _ = program.write_u32(info + 4, x as u32);
                let _ = program.write_u32(info + 8, y as u32);
                send(&ctx, program, mc, MCM_HITTEST, 0, info)
            };
            assert_eq!(hit(&mut program, 8, 1, 1), u32::MAX, "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, mc, MCM_HITTEST, 0, 0), u32::MAX);
            let g = crate::win32::monthcal::geometry(&ctx, mc, None);
            let t = g.title(0);
            assert_eq!(hit(&mut program, MCHITTESTINFO_V1_SIZE, t.left + 2, t.top + 1), MCHT_TITLE, "{ptr_size}");
            let prev = g.prev_button();
            assert_eq!(hit(&mut program, 32, prev.left + 2, prev.top + 2), MCHT_TITLEBTNPREV);
            let next = g.next_button();
            assert_eq!(hit(&mut program, 32, next.left + 2, next.top + 2), MCHT_TITLEBTNNEXT);
            let day = g.day_cell(0, 4, 2);
            assert_eq!(hit(&mut program, 60, day.left + 3, day.top + 3), MCHT_CALENDARDATE, "{ptr_size}");
            assert_eq!(day4(&mut program, info + 16), [2000, 11, 2, 28], "the 28th, a Tuesday");
            assert_eq!(crate::win32::gdi::read_rect(&mut program, info + 32), Some(day), "{ptr_size}: rc");
            assert_eq!((program.read_u32(info + 52).unwrap(), program.read_u32(info + 56).unwrap()), (4, 2), "row, column");
            let trailing = g.day_cell(0, 0, 0);
            assert_eq!(hit(&mut program, 32, trailing.left + 3, trailing.top + 3), MCHT_CALENDARDATEPREV, "{ptr_size}: October 29th");
            assert_eq!(day4(&mut program, info + 16), [2000, 10, 0, 29]);
            let names = g.day_cell(0, -1, 3);
            assert_eq!(hit(&mut program, 32, names.left + 3, names.top + 3), MCHT_CALENDARDAY);
            let today = g.today_rect().unwrap();
            assert_eq!(hit(&mut program, 32, today.left + 20, today.top + 3), MCHT_TODAYLINK, "{ptr_size}");
        }
    }

    /// #626: a click on a day: nothing told on the button going down, then
    /// MCN_SELCHANGE and MCN_SELECT as it goes up (Wine's tests); the
    /// arrows show the months before and after, the selection with them
    /// (MCN_SELCHANGE); "Today:" picks today; Right and Enter. With
    /// MCS_MULTISELECT (up to 7 days at first) the range follows the
    /// pointer, told as it goes, MCN_SELECT at the end; MCM_SETSELRANGE
    /// swaps, and fails past the most days. Both layouts.
    #[test]
    fn a_month_calendars_days_are_picked() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
            put_st(&mut program, ST, [2000, 11, 0, 28, 0, 0, 0, 0]);
            send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
            let g = crate::win32::monthcal::geometry(&ctx, mc, None);
            let centre = |r: crate::win32::gfx::Rect| at(r.left + r.width() / 2, r.top + r.height() / 2);
            send(&ctx, &mut program, mc, 0x0201, 0, centre(g.day_cell(0, 1, 3)));
            assert_eq!(program.take(), vec![], "{ptr_size}: nothing yet");
            send(&ctx, &mut program, mc, 0x0202, 0, centre(g.day_cell(0, 1, 3)));
            let sel = |date: &str| Some(format!("{date}..{date}"));
            assert_eq!(program.take(), vec![Seen(-749, 0, 0, sel("2000-11-08")), Seen(-746, 0, 0, sel("2000-11-08"))], "{ptr_size}");
            send(&ctx, &mut program, mc, 0x0201, 0, centre(g.next_button()));
            send(&ctx, &mut program, mc, 0x0202, 0, centre(g.next_button()));
            assert_eq!(program.take(), vec![Seen(-749, 0, 0, sel("2000-12-08"))], "{ptr_size}: the next month");
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, mc, MCM_SETTODAY, 0, ST);
            send(&ctx, &mut program, mc, 0x0201, 0, centre(g.today_rect().unwrap()));
            send(&ctx, &mut program, mc, 0x0202, 0, centre(g.today_rect().unwrap()));
            assert_eq!(program.take(), vec![Seen(-749, 0, 0, sel("2026-12-17")), Seen(-746, 0, 0, sel("2026-12-17"))], "{ptr_size}: today");
            send(&ctx, &mut program, mc, 0x0100, 0x27, 0);
            send(&ctx, &mut program, mc, 0x0100, 0x0D, 0);
            assert_eq!(program.take(), vec![Seen(-749, 0, 0, sel("2026-12-18")), Seen(-746, 0, 0, sel("2026-12-18"))]);
            // MCS_MULTISELECT.
            let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", MCS_MULTISELECT, (240, 170));
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETMAXSELCOUNT, 0, 0), 7, "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETMAXSELCOUNT, 0, 0), 0);
            let range = 0x7_7300;
            put_st(&mut program, range, [2000, 11, 0, 10, 0, 0, 0, 0]);
            put_st(&mut program, range + 16, [2000, 11, 0, 8, 0, 0, 0, 0]);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETSELRANGE, 0, range), 1);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETSELRANGE, 0, range), 1);
            assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 11, 3, 8], [2000, 11, 5, 10]), "{ptr_size}: swapped");
            put_st(&mut program, range + 16, [2000, 11, 0, 30, 0, 0, 0, 0]);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETSELRANGE, 0, range), 0, "more than 7 days");
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST), 0, "MCS_MULTISELECT has a range");
            program.take();
            let g = crate::win32::monthcal::geometry(&ctx, mc, None);
            send(&ctx, &mut program, mc, 0x0201, 0, centre(g.day_cell(0, 2, 1)));
            send(&ctx, &mut program, mc, 0x0200, 1, centre(g.day_cell(0, 2, 3)));
            send(&ctx, &mut program, mc, 0x0202, 0, centre(g.day_cell(0, 2, 3)));
            let range = |a: &str, b: &str| Some(format!("{a}..{b}"));
            assert_eq!(program.take(), vec![Seen(-749, 0, 0, range("2000-11-13", "2000-11-13")), Seen(-749, 0, 0, range("2000-11-13", "2000-11-15")), Seen(-746, 0, 0, range("2000-11-13", "2000-11-15"))], "{ptr_size}");
        }
    }

    /// #626: MCS_DAYSTATE: the parent is asked which days are bold
    /// (MCN_GETDAYSTATE: the month before the one shown, three months,
    /// into a buffer the control gives) at creation and when the months
    /// change; MCM_SETDAYSTATE takes as many months alone. Both layouts.
    #[test]
    fn a_month_calendar_asks_for_its_bold_days() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            user::destroy_window(&ctx, &mut program, list);
            program.take();
            let params = user::CreateParams { class: "SysMonthCal32".into(), style: 0x5000_0000 | MCS_DAYSTATE, parent: PARENT, width: 240, height: 170, ..Default::default() };
            let mc = user::create_window(&ctx, &mut program, params);
            let today = crate::win32::monthcal::local_today();
            let before = crate::win32::clock::calendar::Date { year: i64::from(today[0]), month: i64::from(today[1]), day: 1 }.add_months(-1);
            let asked = program.take();
            assert_eq!(asked.iter().filter(|s| s.0 == -747).count(), 1, "{ptr_size}: {asked:?}");
            assert_eq!(asked.iter().find(|s| s.0 == -747).unwrap().1, 3);
            assert_eq!(asked.iter().find(|s| s.0 == -747).unwrap().3, Some(format!("{:04}-{:02}-01", before.year, before.month)));
            assert_eq!(crate::win32::monthcal::with_cal(&ctx, mc, |c| c.day_states.clone()), vec![1 << 4; 3], "{ptr_size}: kept");
            put_st(&mut program, ST, [2000, 11, 0, 28, 0, 0, 0, 0]);
            send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
            let asked: Vec<Seen> = program.take().into_iter().filter(|s| s.0 == -747).collect();
            assert_eq!(asked, vec![Seen(-747, 3, 0, Some("2000-10-01".into()))], "{ptr_size}: another month");
            let states = 0x7_7900;
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETDAYSTATE, 3, states), 1);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETDAYSTATE, 2, states), 0, "{ptr_size}: not the months shown");
        }
    }

    /// #626: a larger month calendar shows as many months as fit, side by
    /// side (MCM_GETCALENDARCOUNT, MCM_GETMONTHRANGE), the selection's
    /// month first; it is painted (its title, its days). Both layouts.
    #[test]
    fn a_month_calendar_shows_as_many_months_as_fit() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(PARENT) {
                (window.width, window.height) = (1000, 700);
            }
            let g = crate::win32::monthcal::geometry(&ctx, mc, None);
            user::set_window_pos(&ctx, &mut program, mc, 0, 0, 0, 2 * g.month.0 + 6, g.month.1 + g.today, 0x4 | 0x10 | 0x2);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETCALENDARCOUNT, 0, 0), 2, "{ptr_size}");
            put_st(&mut program, ST, [2000, 11, 0, 28, 0, 0, 0, 0]);
            send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
            let range = 0x7_7300;
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_VISIBLE, range), 2);
            assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 11, 3, 1], [2000, 12, 0, 31]), "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_DAYSTATE, range), 4);
            assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 10, 0, 29], [2001, 1, 6, 6]), "Wine's numbers");
            month_cal_proc(&ctx, &mut program, mc, 0x000F, 0, 0);
            let g = crate::win32::monthcal::geometry(&ctx, mc, None);
            assert!(dark_pixels(&ctx, mc, g.title(1)) > 20, "{ptr_size}: December's title");
            assert!(dark_pixels(&ctx, mc, g.day_cell(1, 2, 3)) > 3, "a day");
        }
    }

    /// #626: a date filter (HDFT_ISDATE) is edited with a date picker over
    /// its cell (the filter's date, its month picked): digits typed move
    /// field to field; each date is taken when the timeout is up
    /// (N_FILTERCHANGE); Enter keeps the last one, Escape drops the
    /// change; HDM_GETITEM gives the SYSTEMTIME. Both layouts.
    #[test]
    fn a_date_filter_is_picked_with_a_date_picker() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_FILTERBAR);
            let h = ListFont::of(&ctx, list).header_height();
            with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISDATE, date: [2026, 12, 4, 17, 0, 0, 0, 0], ..Filter::default() });
            send(&ctx, &mut program, header, 0x0201, 0, at(50, h + 3));
            let picker = with_header(&ctx, header, |hd| hd.filter_edit).expect("a picker").hwnd;
            assert_eq!(ctx.shared.borrow().gui.window(picker).map(|w| (w.class.clone(), w.title.clone(), w.parent)), Some(("SysDateTimePick32".into(), "12/17/2026".into(), header)), "{ptr_size}");
            assert_eq!(ctx.shared.borrow().gui.focus_hwnd, picker);
            assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None)]);
            for ch in ['0', '1'] {
                send(&ctx, &mut program, picker, 0x0102, ch as u32, 0);
            }
            header_proc(&ctx, &mut program, header, 0x0113, 0x4846, 0);
            assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None)], "{ptr_size}: January 17th");
            for ch in ['0', '5', '2', '0', '2', '7'] {
                send(&ctx, &mut program, picker, 0x0102, ch as u32, 0);
            }
            send(&ctx, &mut program, picker, 0x0100, 0x0D, 0);
            assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
            assert!(ctx.shared.borrow().gui.window(picker).is_none(), "gone");
            let (item, date) = (0x7_1000, 0x7_1100);
            let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
            for (field, value) in [(0, HDI_FILTER), (9, 0), (10, date)] {
                hditem.set(&mut program, field, value);
            }
            assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMW, 0, item), 1);
            let words: Vec<u16> = program.read_bytes(date, 16).unwrap().chunks(2).map(|w| u16::from_le_bytes([w[0], w[1]])).collect();
            assert_eq!((hditem.get32(&mut program, 9), words), (HDFT_ISDATE, vec![2027, 1, 2, 5, 0, 0, 0, 0]), "{ptr_size}: a Tuesday");
            // Escape: the change dropped.
            send(&ctx, &mut program, header, 0x0201, 0, at(50, h + 3));
            let picker = with_header(&ctx, header, |hd| hd.filter_edit).unwrap().hwnd;
            send(&ctx, &mut program, picker, 0x0100, 0x26, 0);
            send(&ctx, &mut program, picker, 0x0100, 0x1B, 0);
            assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
            // No date: today's, and a click on its calendar's day is taken.
            with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISDATE | HDFT_HASNOVALUE, ..Filter::default() });
            send(&ctx, &mut program, header, 0x0201, 0, at(50, h + 3));
            let picker = with_header(&ctx, header, |hd| hd.filter_edit).unwrap().hwnd;
            send(&ctx, &mut program, picker, 0x0100, 0x73, 0);
            let mc = send(&ctx, &mut program, picker, DTM_GETMONTHCAL, 0, 0);
            assert_ne!(mc, 0, "{ptr_size}: F4");
            let cell = crate::win32::monthcal::geometry(&ctx, mc, None).day_cell(0, 2, 3);
            send(&ctx, &mut program, mc, 0x0201, 0, at(cell.left + 4, cell.top + 4));
            send(&ctx, &mut program, mc, 0x0202, 0, at(cell.left + 4, cell.top + 4));
            send(&ctx, &mut program, picker, 0x0100, 0x0D, 0);
            assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None), Seen(N_FILTERCHANGE, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
            assert_eq!(with_header(&ctx, header, |hd| hd.items[0].filter.kind), HDFT_ISDATE, "a date now");
        }
    }

    // ── The up-down control (#635) ──

    use crate::win32::updown::{
        UDM_GETACCEL, UDM_GETBASE, UDM_GETBUDDY, UDM_GETPOS, UDM_GETPOS32, UDM_GETRANGE, UDM_GETRANGE32, UDM_SETACCEL, UDM_SETBASE, UDM_SETBUDDY, UDM_SETPOS, UDM_SETPOS32, UDM_SETRANGE, UDM_SETRANGE32, UDS_ALIGNRIGHT, UDS_ARROWKEYS, UDS_AUTOBUDDY, UDS_SETBUDDYINT,
    };

    /// An up-down in the program's window (`style`), after an Edit at
    /// (10, 10) 100 x 24 made just before it.
    fn updown_with_edit(ptr_size: u32, style: u32) -> (ApiContext, Program, u32, u32) {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        user::destroy_window(&ctx, &mut program, list);
        let params = user::CreateParams { class: "Edit".into(), style: 0x5080_0000, parent: PARENT, x: 10, y: 10, width: 100, height: 24, menu: 1, ..Default::default() };
        let edit = user::create_window(&ctx, &mut program, params);
        let params = user::CreateParams { class: "msctls_updown32".into(), style: 0x5000_0000 | style, parent: PARENT, x: 120, y: 10, width: 16, height: 24, menu: 2, ..Default::default() };
        let ud = user::create_window(&ctx, &mut program, params);
        assert!(edit != 0 && ud != 0);
        program.take();
        program.commands.clear();
        (ctx, program, edit, ud)
    }

    /// A window's text (WM_GETTEXT).
    fn text_of(ctx: &ApiContext, program: &mut Program, hwnd: u32) -> String {
        let buffer = 0x7_7A00;
        let len = send(ctx, program, hwnd, 0x000D, 64, buffer) as usize;
        String::from_utf8(program.read_bytes(buffer, len).unwrap()).unwrap()
    }

    fn set_text(ctx: &ApiContext, program: &mut Program, hwnd: u32, text: &str) {
        let buffer = 0x7_7B00;
        program.write_bytes(buffer, &[text.as_bytes(), b"\0"].concat()).unwrap();
        send(ctx, program, hwnd, 0x000C, 0, buffer);
    }

    const UDN_DELTAPOS: i32 = -722;

    /// #635: what an up-down answers, as Wine's tests find Windows':
    /// the range 100 down to 0 at first (UDM_GETRANGE MAKELONG(max,
    /// min)); UDM_SETPOS's old value, kept within the range; UDM_GETPOS's
    /// HIWORD 1 without UDS_SETBUDDYINT; UDM_SETPOS32 and UDM_GETPOS32
    /// (its error through the pointer); UDM_SETRANGE32 and
    /// UDM_GETRANGE32; UDM_SETBASE 10 or 16 (the old one), else 0;
    /// UDM_GETACCEL's three accelerations, UDM_SETACCEL's; no buddy;
    /// vertical, 16 wide. Both layouts.
    #[test]
    fn an_up_down_answers_as_windows_does() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, _, ud) = updown_with_edit(ptr_size, 0);
            assert_eq!(ctx.shared.borrow().gui.window(ud).map(|w| w.width), Some(17), "{ptr_size}: as wide as a scroll bar is thick (#859)");
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), 0);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETRANGE, 0, 0), 100 << 16, "{ptr_size}: 100 down to 0");
            send(&ctx, &mut program, ud, UDM_SETRANGE, 0, 100);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETRANGE, 0, 0), 100);
            assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS, 0, 5), 0);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 5 | 1 << 16, "{ptr_size}: no UDS_SETBUDDYINT");
            assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS, 0, 0), 5);
            assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS, 0, 0xFFFF), 0, "-1");
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0) & 0xFFFF, 0, "kept within");
            assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS, 0, 101), 0);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0) & 0xFFFF, 100);
            let err = 0x7_7C00;
            send(&ctx, &mut program, ud, UDM_SETRANGE32, -10i32 as u32, 1000);
            assert_eq!(send(&ctx, &mut program, ud, UDM_SETPOS32, 0, 500), 100);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS32, 0, err), 500, "{ptr_size}");
            assert_eq!(program.read_u32(err), Some(1));
            send(&ctx, &mut program, ud, UDM_GETRANGE32, err, err + 4);
            assert_eq!((program.read_u32(err), program.read_u32(err + 4)), (Some(-10i32 as u32), Some(1000)));
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETBASE, 0, 0), 10);
            assert_eq!(send(&ctx, &mut program, ud, UDM_SETBASE, 11, 0), 0, "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, ud, UDM_SETBASE, 16, 0), 10);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETBASE, 0, 0), 16);
            let accel = 0x7_7D00;
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETACCEL, 0, 0), 3);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETACCEL, 3, accel), 3);
            let got: Vec<u32> = (0..6).map(|i| program.read_u32(accel + 4 * i).unwrap()).collect();
            assert_eq!(got, vec![0, 1, 2, 5, 5, 20], "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, ud, UDM_SETACCEL, 1, accel + 8), 1);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETACCEL, 0, 0), 1);
            assert_eq!(program.take(), vec![]);
        }
    }

    /// #635: a buddy (UDS_AUTOBUDDY: the Edit made just before) beside
    /// it (UDS_ALIGNRIGHT: the edit 16 narrower, the up-down over its
    /// border) shows the value (UDS_SETBUDDYINT); a click on the upper
    /// arrow asks the parent (UDN_DELTAPOS: iPos, iDelta), shows it and
    /// tells it (WM_VSCROLL SB_THUMBPOSITION, at the release
    /// SB_ENDSCROLL); refused, the value stays but the parent is told
    /// all the same. Up and Down on the edit step it (UDS_ARROWKEYS); its
    /// text read back ("21st" or one out of the range: no value, the last
    /// one and UDM_GETPOS's error); thousands
    /// separators; base 16; gone with the up-down, the edit's own
    /// procedure again. Both layouts.
    #[test]
    fn an_up_down_steps_its_buddy() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, edit, ud) = updown_with_edit(ptr_size, UDS_AUTOBUDDY | UDS_SETBUDDYINT | UDS_ALIGNRIGHT | UDS_ARROWKEYS);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), edit, "{ptr_size}");
            let place = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
            assert_eq!((place(edit), place(ud)), ((10, 10, 84, 24), (92, 10, 18, 24)), "{ptr_size}: to the buddy's old edge (#859)");
            send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 10);
            send(&ctx, &mut program, ud, UDM_SETPOS32, 0, 5);
            assert_eq!(text_of(&ctx, &mut program, edit), "5");
            program.scrolls.clear();
            send(&ctx, &mut program, ud, 0x0201, 0, at(8, 5));
            assert_eq!(program.take(), vec![Seen(UDN_DELTAPOS, 5, 1, None)], "{ptr_size}");
            assert_eq!(text_of(&ctx, &mut program, edit), "6");
            assert_eq!(ctx.shared.borrow().gui.focus_hwnd, edit, "the edit takes the focus");
            send(&ctx, &mut program, ud, 0x0202, 0, at(8, 5));
            assert_eq!(core::mem::take(&mut program.scrolls), vec![(0x115, 4 | 6 << 16, ud), (0x115, 8 | 6 << 16, ud)], "{ptr_size}");
            assert_eq!(ctx.shared.borrow().gui.capture, 0);
            // Refused.
            program.answers.insert(UDN_DELTAPOS, 1);
            send(&ctx, &mut program, ud, 0x0201, 0, at(8, 20));
            send(&ctx, &mut program, ud, 0x0202, 0, at(8, 20));
            assert_eq!(program.take(), vec![Seen(UDN_DELTAPOS, 6, -1, None)]);
            assert_eq!(text_of(&ctx, &mut program, edit), "6", "{ptr_size}: refused");
            assert_eq!(program.scrolls[0], (0x115, 4 | 6 << 16, ud), "told all the same");
            program.answers.clear();
            // The keys, on the edit.
            send(&ctx, &mut program, edit, 0x0100, 0x26, 0);
            send(&ctx, &mut program, edit, 0x0100, 0x26, 0);
            assert_eq!(text_of(&ctx, &mut program, edit), "8", "{ptr_size}: Up");
            send(&ctx, &mut program, edit, 0x0100, 0x28, 0);
            assert_eq!(text_of(&ctx, &mut program, edit), "7");
            for _ in 0..5 {
                send(&ctx, &mut program, edit, 0x0100, 0x26, 0);
            }
            assert_eq!(text_of(&ctx, &mut program, edit), "10", "{ptr_size}: not past the top");
            // Read back.
            set_text(&ctx, &mut program, edit, "3");
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 3);
            set_text(&ctx, &mut program, edit, "21st");
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 3 | 1 << 16, "{ptr_size}: no value");
            set_text(&ctx, &mut program, edit, "11");
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 3 | 1 << 16, "out of the range: not taken");
            send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 100_000);
            send(&ctx, &mut program, ud, UDM_SETPOS32, 0, 12345);
            assert_eq!(text_of(&ctx, &mut program, edit), "12,345", "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS32, 0, 0), 12345);
            send(&ctx, &mut program, ud, UDM_SETBASE, 16, 0);
            assert_eq!(text_of(&ctx, &mut program, edit), "0x3039");
            // Gone: the edit's own procedure.
            user::destroy_window(&ctx, &mut program, ud);
            assert_eq!(ctx.shared.borrow().gui.window(edit).map(|w| w.wndproc), Some(ctx.builtin_proc("OTW_EditProc")), "{ptr_size}");
        }
    }

    /// #644: IrfanView's Print Preview (dialog 1032). Its margins: an
    /// up-down with UDS_AUTOBUDDY | UDS_ARROWKEYS left of the edit made
    /// before it, not aligned (both stay where the dialog put them) and
    /// without UDS_SETBUDDYINT: a click asks the dialog (UDN_DELTAPOS) and
    /// tells it (WM_VSCROLL), the edit's text is the dialog's to set and
    /// is left alone, the edit takes the focus and, at the release, has
    /// its text selected; Up on the edit asks the dialog too. Its copies:
    /// UDS_SETBUDDYINT | UDS_ARROWKEYS with no buddy until UDM_SETBUDDY,
    /// which subclasses the edit then: the arrow and Up and Down step the
    /// number in it. Both layouts.
    #[test]
    fn up_downs_as_irfanviews_print_preview_has_them() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            user::destroy_window(&ctx, &mut program, list);
            let make = |program: &mut Program, class: &str, style: u32, (x, y, w, h): (i32, i32, i32, i32), id: u32| {
                let params = user::CreateParams { class: class.into(), ex_style: if class == "Edit" { 0x200 } else { 0 }, style: 0x5000_0000 | style, parent: PARENT, x, y, width: w, height: h, menu: id, ..Default::default() };
                user::create_window(&ctx, program, params)
            };
            let margin = make(&mut program, "Edit", 0x80, (133, 330, 46, 20), 0x71C);
            let ud = make(&mut program, "msctls_updown32", UDS_AUTOBUDDY | UDS_ARROWKEYS, (112, 330, 16, 20), 0x406);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), margin, "{ptr_size}");
            let place = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
            assert_eq!((place(margin), place(ud)), ((133, 330, 46, 20), (112, 330, 17, 20)), "{ptr_size}: not aligned, not moved");
            send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 1000);
            set_text(&ctx, &mut program, margin, "0.00");
            program.take();
            program.scrolls.clear();
            send(&ctx, &mut program, ud, 0x0201, 0, at(8, 4));
            assert_eq!(program.take(), vec![Seen(UDN_DELTAPOS, 0, 1, None)], "{ptr_size}");
            send(&ctx, &mut program, ud, 0x0202, 0, at(8, 4));
            assert_eq!(core::mem::take(&mut program.scrolls), vec![(0x115, 4 | 1 << 16, ud), (0x115, 8 | 1 << 16, ud)], "{ptr_size}");
            assert_eq!(text_of(&ctx, &mut program, margin), "0.00", "{ptr_size}: the dialog's to set");
            assert_eq!(ctx.shared.borrow().gui.focus_hwnd, margin);
            assert_eq!(send(&ctx, &mut program, margin, 0x00B0, 0, 0), 4 << 16, "{ptr_size}: EM_GETSEL, all of it");
            send(&ctx, &mut program, margin, 0x0100, 0x26, 0);
            assert_eq!(program.take(), vec![Seen(UDN_DELTAPOS, 1, 1, None)], "{ptr_size}: Up on the edit");
            // The copies.
            let copies = make(&mut program, "Edit", 0x2000, (415, 488, 30, 20), 0x72D);
            let spin = make(&mut program, "msctls_updown32", UDS_SETBUDDYINT | UDS_ARROWKEYS, (446, 488, 16, 20), 0x405);
            assert_eq!(send(&ctx, &mut program, spin, UDM_GETBUDDY, 0, 0), 0, "{ptr_size}: no UDS_AUTOBUDDY");
            send(&ctx, &mut program, spin, UDM_SETBUDDY, copies, 0);
            send(&ctx, &mut program, spin, UDM_SETRANGE32, 1, 999);
            send(&ctx, &mut program, spin, UDM_SETPOS32, 0, 1);
            assert_eq!(text_of(&ctx, &mut program, copies), "1");
            send(&ctx, &mut program, spin, 0x0201, 0, at(8, 4));
            send(&ctx, &mut program, spin, 0x0202, 0, at(8, 4));
            assert_eq!(text_of(&ctx, &mut program, copies), "2", "{ptr_size}: the arrow");
            send(&ctx, &mut program, copies, 0x0100, 0x26, 0);
            send(&ctx, &mut program, copies, 0x0100, 0x26, 0);
            send(&ctx, &mut program, copies, 0x0100, 0x28, 0);
            assert_eq!(text_of(&ctx, &mut program, copies), "3", "{ptr_size}: Up, Up, Down");
            assert_eq!(send(&ctx, &mut program, spin, UDM_GETPOS32, 0, 0), 3);
        }
    }

    /// #645: beside an edit (UDS_ALIGNRIGHT) the up-down draws the
    /// edit's border round itself in the edit's colours as they are: in
    /// a themed program the accent while the edit has the focus, the
    /// theme's line when it has not; the edit's field inside, so the two
    /// look like one control. The edit's focus coming or going redraws
    /// it, with or without UDS_ARROWKEYS; without it Up on the edit does
    /// not step. Classic: the grey line either way. Both layouts.
    #[test]
    fn an_up_down_beside_an_edit_wears_the_edits_border() {
        use crate::win32::uxtheme::look;
        for ptr_size in [4, 8] {
            for themed in [true, false] {
                let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
                user::destroy_window(&ctx, &mut program, list);
                ctx.shared.borrow_mut().uxtheme.themed = themed;
                let params = user::CreateParams { class: "Edit".into(), ex_style: 0x200, style: 0x5000_0000, parent: PARENT, x: 10, y: 10, width: 100, height: 24, menu: 1, ..Default::default() };
                let edit = user::create_window(&ctx, &mut program, params);
                let params = user::CreateParams { class: "Button".into(), style: 0x5000_0000, parent: PARENT, x: 10, y: 60, width: 60, height: 24, menu: 3, ..Default::default() };
                let button = user::create_window(&ctx, &mut program, params);
                let params = user::CreateParams { class: "msctls_updown32".into(), style: 0x5000_0000 | UDS_AUTOBUDDY | UDS_SETBUDDYINT | UDS_ALIGNRIGHT, parent: PARENT, x: 120, y: 10, width: 16, height: 24, menu: 2, ..Default::default() };
                let ud = user::create_window(&ctx, &mut program, params);
                assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), edit, "{ptr_size}");
                send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 10);
                send(&ctx, &mut program, ud, UDM_SETPOS32, 0, 5);
                let (w, h) = ctx.shared.borrow().gui.window(ud).map(|w| (w.width, w.height)).unwrap();
                let draw = |program: &mut Program| {
                    crate::win32::updown::updown_proc(&ctx, program, ud, 0x000F, 0, 0);
                    (list_pixel(&ctx, ud, w - 1, h / 2), list_pixel(&ctx, ud, w / 2, 0), list_pixel(&ctx, ud, w - 2, h / 2), list_pixel(&ctx, ud, 1, h / 2))
                };
                let dirty = || !ctx.shared.borrow().gui.window(ud).unwrap().update.is_empty();
                user::set_focus(&ctx, &mut program, button);
                draw(&mut program);
                user::set_focus(&ctx, &mut program, edit);
                assert!(dirty(), "{ptr_size} {themed}: the edit's focus redraws it");
                let (side, top, inner, spacer) = draw(&mut program);
                let field = if themed { look::FIELD } else { crate::win32::gdi::sys_color(5) };
                if themed {
                    assert_eq!((side, top), (crate::win32::theme::accent(), crate::win32::theme::accent()), "{ptr_size}: focused, the accent");
                } else {
                    assert_eq!((side, top), (0x7A7A7A, 0x7A7A7A), "{ptr_size}: classic");
                }
                assert_eq!((inner, spacer), (field, field), "{ptr_size} {themed}: the edit's field");
                user::set_focus(&ctx, &mut program, button);
                assert!(dirty(), "{ptr_size} {themed}: and its losing it");
                let (side, top, _, _) = draw(&mut program);
                let line = if themed { look::LINE } else { 0x7A7A7A };
                assert_eq!((side, top), (line, line), "{ptr_size} {themed}: not focused");
                // No UDS_ARROWKEYS: Up on the edit is the edit's.
                send(&ctx, &mut program, edit, 0x0100, 0x26, 0);
                assert_eq!(text_of(&ctx, &mut program, edit), "5", "{ptr_size}");
            }
        }
    }

    /// #635: UDS_SETBUDDYINT counts as it was at creation (Wine's
    /// test_UDS_SETBUDDYINT): given later, the buddy shows nothing; taken
    /// away later, it still does. UDM_SETBUDDY to another window shrinks
    /// that one too and gives the old buddy back. Both layouts.
    #[test]
    fn an_up_downs_buddy_int_is_fixed_at_creation() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, edit, ud) = updown_with_edit(ptr_size, UDS_AUTOBUDDY);
            let style = ctx.shared.borrow().gui.window(ud).map(user::full_style).unwrap();
            user::set_style(&ctx, &mut program, ud, -16, style | UDS_SETBUDDYINT);
            send(&ctx, &mut program, ud, UDM_SETPOS, 0, 20);
            assert_eq!(text_of(&ctx, &mut program, edit), "", "{ptr_size}");
            let (ctx, mut program, edit, ud) = updown_with_edit(ptr_size, UDS_AUTOBUDDY | UDS_SETBUDDYINT | UDS_ALIGNRIGHT);
            let style = ctx.shared.borrow().gui.window(ud).map(user::full_style).unwrap();
            user::set_style(&ctx, &mut program, ud, -16, style & !UDS_SETBUDDYINT);
            send(&ctx, &mut program, ud, UDM_SETPOS, 0, 20);
            assert_eq!(text_of(&ctx, &mut program, edit), "20", "{ptr_size}");
            let params = user::CreateParams { class: "Edit".into(), style: 0x5080_0000, parent: PARENT, x: 10, y: 50, width: 100, height: 24, ..Default::default() };
            let other = user::create_window(&ctx, &mut program, params);
            assert_eq!(send(&ctx, &mut program, ud, UDM_SETBUDDY, other, 0), edit);
            let place = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width)).unwrap();
            assert_eq!((place(other), place(ud)), ((10, 50, 84), (92, 50, 18)), "{ptr_size}");
        }
    }

    /// #635: held, an arrow repeats: after the first wait (500 ms) by the
    /// first acceleration's step, then each acceleration's after its
    /// seconds (1, 5, 20 a step); the wheel steps a notch. Let go, the
    /// timers stop. Both layouts.
    #[test]
    fn a_held_up_down_arrow_speeds_up() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, _, ud) = updown_with_edit(ptr_size, 0);
            send(&ctx, &mut program, ud, UDM_SETRANGE32, 0, 1000);
            let timers = |ctx: &ApiContext| ctx.shared.borrow().gui.timers.iter().filter(|t| t.hwnd == ud).map(|t| (t.id, t.interval)).collect::<Vec<_>>();
            send(&ctx, &mut program, ud, 0x0201, 0, at(8, 3));
            assert_eq!(timers(&ctx), vec![(1, 500)], "{ptr_size}");
            assert_eq!(ctx.shared.borrow().gui.capture, ud);
            let pos = |program: &mut Program| send(&ctx, program, ud, UDM_GETPOS32, 0, 0);
            assert_eq!(pos(&mut program), 1);
            send(&ctx, &mut program, ud, 0x0113, 1, 0);
            assert_eq!((pos(&mut program), timers(&ctx)), (2, vec![(2, 2001)]), "{ptr_size}");
            send(&ctx, &mut program, ud, 0x0113, 2, 0);
            assert_eq!((pos(&mut program), timers(&ctx)), (7, vec![(2, 5001)]));
            send(&ctx, &mut program, ud, 0x0113, 2, 0);
            send(&ctx, &mut program, ud, 0x0113, 2, 0);
            assert_eq!(pos(&mut program), 47, "{ptr_size}");
            send(&ctx, &mut program, ud, 0x0202, 0, at(8, 3));
            assert_eq!((timers(&ctx), ctx.shared.borrow().gui.capture), (vec![], 0));
            send(&ctx, &mut program, ud, 0x020A, (120 << 16) as u32, 0);
            assert_eq!(pos(&mut program), 48, "{ptr_size}: the wheel");
            assert_eq!(program.take().len(), 6, "a UDN_DELTAPOS a step");
        }
    }

    /// #635: CreateUpDownControl makes one and sets its buddy, range
    /// and value. Both layouts.
    #[test]
    fn create_up_down_control_sets_buddy_range_and_value() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, edit, _) = updown_with_edit(ptr_size, 0);
            let args = [0x5000_0000 | UDS_SETBUDDYINT | UDS_ALIGNRIGHT, 0, 0, 0, 0, PARENT, 7, 0, edit, 50, 0, 30];
            let ud = crate::win32::commctrl::dispatch(&ctx, &mut program, "CreateUpDownControl", &args).unwrap().value;
            assert_ne!(ud, 0, "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETBUDDY, 0, 0), edit);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETRANGE, 0, 0), 50);
            assert_eq!(send(&ctx, &mut program, ud, UDM_GETPOS, 0, 0), 30);
            assert_eq!(text_of(&ctx, &mut program, edit), "30", "{ptr_size}");
            assert_eq!(ctx.shared.borrow().gui.window(ud).map(|w| w.id), Some(7));
        }
    }

    // ── The month calendar's views (#633) ──

    /// #633: MCM_SETCURRENTVIEW (MCMV_YEAR to MCMV_CENTURY; another
    /// fails) and MCM_GETCURRENTVIEW; MCN_VIEWCHANGE (the old view and
    /// the new) each time it is another. A click on the title zooms out
    /// (the month's year, the decade, the century; no further), on a
    /// cell back in (a decade, a year, a month); the arrows go by years
    /// in the year view; the hit test finds a view's cells (the first
    /// day theirs, a decade's years outside it MCHT_CALENDARDATEPREV and
    /// NEXT). Both layouts.
    #[test]
    fn a_month_calendar_zooms_out_and_in() {
        use crate::win32::monthcal::{MCM_GETCURRENTVIEW, MCM_SETCURRENTVIEW, MCMV_CENTURY, MCMV_DECADE, MCMV_MONTH, MCMV_YEAR, MCHT_CALENDARDATENEXT};
        const VIEWCHANGE: i32 = -750;
        for ptr_size in [4, 8] {
            let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
            program.take();
            let g = crate::win32::monthcal::geometry(&ctx, mc, None);
            let view = |program: &mut Program| send(&ctx, program, mc, MCM_GETCURRENTVIEW, 0, 0);
            let header = |program: &mut Program| grid_name(&ctx, program, mc, crate::win32::monthcal::MCGIP_CALENDARHEADER, 0, 0, 0);
            assert_eq!((view(&mut program), header(&mut program)), (MCMV_MONTH, "December 2026".to_string()), "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, 4), 0);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_YEAR), 1);
            assert_eq!((view(&mut program), header(&mut program)), (MCMV_YEAR, "2026".to_string()));
            assert_eq!(program.take(), vec![Seen(VIEWCHANGE, 0, 1, None)], "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_YEAR), 1);
            assert_eq!(program.take(), vec![], "the same: not told");
            let t = g.title(0);
            let title = at(t.left + t.width() / 2, t.top + 4);
            let click = |program: &mut Program, point: u32| {
                send(&ctx, program, mc, 0x0201, 0, point);
                send(&ctx, program, mc, 0x0202, 0, point);
            };
            click(&mut program, title);
            assert_eq!((view(&mut program), header(&mut program)), (MCMV_DECADE, "2020-2029".to_string()), "{ptr_size}");
            click(&mut program, title);
            assert_eq!((view(&mut program), header(&mut program)), (MCMV_CENTURY, "2000-2099".to_string()));
            click(&mut program, title);
            assert_eq!(view(&mut program), MCMV_CENTURY, "no further");
            assert_eq!(program.take(), vec![Seen(VIEWCHANGE, 1, 2, None), Seen(VIEWCHANGE, 2, 3, None)], "{ptr_size}");
            let cell = |k: i64| {
                let r = g.view_cell(0, k);
                at(r.left + r.width() / 2, r.top + r.height() / 2)
            };
            // The century's fourth cell: the 2020s.
            click(&mut program, cell(3));
            assert_eq!((view(&mut program), header(&mut program)), (MCMV_DECADE, "2020-2029".to_string()), "{ptr_size}");
            // The hit test: 2019 before the decade, 2030 after it.
            let info = 0x7_7800;
            let hit = |program: &mut Program, point: u32| {
                let _ = program.write_u32(info, MCHITTESTINFO_V1_SIZE);
                let _ = program.write_u32(info + 4, point & 0xFFFF);
                let _ = program.write_u32(info + 8, point >> 16);
                let code = send(&ctx, program, mc, MCM_HITTEST, 0, info);
                (code, day4(program, info + 16))
            };
            assert_eq!(hit(&mut program, cell(0)), (MCHT_CALENDARDATEPREV, [2019, 1, 2, 1]), "{ptr_size}");
            assert_eq!(hit(&mut program, cell(11)), (MCHT_CALENDARDATENEXT, [2030, 1, 2, 1]));
            assert_eq!(hit(&mut program, cell(7)).0, MCHT_CALENDARDATE);
            click(&mut program, cell(7));
            assert_eq!((view(&mut program), header(&mut program)), (MCMV_YEAR, "2026".to_string()), "{ptr_size}");
            // The arrows: a year on, and back.
            let next = g.next_button();
            click(&mut program, at(next.left + 2, next.top + 2));
            assert_eq!(header(&mut program), "2027", "{ptr_size}");
            let prev = g.prev_button();
            click(&mut program, at(prev.left + 2, prev.top + 2));
            assert_eq!(header(&mut program), "2026");
            // December: the month view, the selection kept.
            click(&mut program, cell(11));
            assert_eq!((view(&mut program), header(&mut program)), (MCMV_MONTH, "December 2026".to_string()), "{ptr_size}");
            assert_eq!(program.take(), vec![Seen(VIEWCHANGE, 3, 2, None), Seen(VIEWCHANGE, 2, 1, None), Seen(VIEWCHANGE, 1, 0, None)], "{ptr_size}");
            send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST);
            assert_eq!(day4(&mut program, ST), [2026, 12, 4, 17]);
            // MCM_SETCURRENTVIEW back to the month: the selection's.
            send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_DECADE);
            send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_MONTH);
            assert_eq!(header(&mut program), "December 2026", "{ptr_size}");
            month_cal_proc(&ctx, &mut program, mc, 0x000F, 0, 0);
        }
    }

    /// #643: the keyboard in the year, decade and century views:
    /// Ctrl+Up zooms out (from the month view to the selection's year);
    /// the arrows move the cell it is on (Left and Right one, Up and Down
    /// a row of four), the calendar following it into the next or last
    /// year; Home and End go to the period's first and last cell; PageUp
    /// and PageDown a year, decade or century (Ctrl: as many as shown);
    /// Enter and Ctrl+Down zoom in on the cell; a cell past
    /// MCM_SETRANGE's limit is not gone to. The cell is drawn as
    /// selected; the selection itself stays. Both layouts.
    #[test]
    fn a_month_calendars_views_go_by_the_keyboard() {
        use crate::win32::monthcal::{MCM_GETCURRENTVIEW, MCM_SETRANGE, MCMV_CENTURY, MCMV_DECADE, MCMV_MONTH, MCMV_YEAR};
        const VIEWCHANGE: i32 = -750;
        for ptr_size in [4, 8] {
            let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
            program.take();
            let view = |program: &mut Program| send(&ctx, program, mc, MCM_GETCURRENTVIEW, 0, 0);
            let header = |program: &mut Program| grid_name(&ctx, program, mc, crate::win32::monthcal::MCGIP_CALENDARHEADER, 0, 0, 0);
            let focus = || crate::win32::monthcal::with_cal(&ctx, mc, |c| c.view_focus(1));
            let ymd = |d: crate::win32::clock::calendar::Date| (d.year, d.month);
            let ctrl = |on: bool| ctx.shared.borrow_mut().gui.keys[0x11] = if on { 0x80 } else { 0 };
            let key = |program: &mut Program, vk: u32| {
                send(&ctx, program, mc, 0x0100, vk, 0);
            };
            let ctrl_key = |program: &mut Program, vk: u32| {
                ctrl(true);
                key(program, vk);
                ctrl(false);
            };
            // Out to the year: December 2026's cell.
            ctrl_key(&mut program, 0x26);
            assert_eq!((view(&mut program), header(&mut program), ymd(focus())), (MCMV_YEAR, "2026".to_string(), (2026, 12)), "{ptr_size}");
            key(&mut program, 0x27);
            assert_eq!((header(&mut program), ymd(focus())), ("2027".to_string(), (2027, 1)), "{ptr_size}: Right, into the next year");
            key(&mut program, 0x25);
            assert_eq!((header(&mut program), ymd(focus())), ("2026".to_string(), (2026, 12)));
            key(&mut program, 0x26);
            assert_eq!(ymd(focus()), (2026, 8), "{ptr_size}: Up, a row of four");
            key(&mut program, 0x28);
            assert_eq!(ymd(focus()), (2026, 12));
            key(&mut program, 0x24);
            assert_eq!(ymd(focus()), (2026, 1), "{ptr_size}: Home");
            key(&mut program, 0x23);
            assert_eq!(ymd(focus()), (2026, 12), "End");
            key(&mut program, 0x21);
            assert_eq!((header(&mut program), ymd(focus())), ("2025".to_string(), (2025, 12)), "{ptr_size}: PageUp");
            key(&mut program, 0x22);
            assert_eq!((header(&mut program), ymd(focus())), ("2026".to_string(), (2026, 12)));
            // Drawn as selected: August's cell after Up, not December's.
            key(&mut program, 0x26);
            month_cal_proc(&ctx, &mut program, mc, 0x000F, 0, 0);
            let g = crate::win32::monthcal::geometry(&ctx, mc, None);
            let (aug, dec) = (g.view_cell(0, 7), g.view_cell(0, 11));
            assert_eq!(list_pixel(&ctx, mc, aug.left + 2, aug.top + 2), 0xCCE8FF, "{ptr_size}");
            assert_ne!(list_pixel(&ctx, mc, dec.left + 2, dec.top + 2), 0xCCE8FF);
            // Enter: August 2026, the selection kept.
            key(&mut program, 0x0D);
            assert_eq!((view(&mut program), header(&mut program)), (MCMV_MONTH, "August 2026".to_string()), "{ptr_size}");
            send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST);
            assert_eq!(day4(&mut program, ST), [2026, 12, 4, 17]);
            // The decade: ten years, Right past 2029 to the next.
            ctrl_key(&mut program, 0x26);
            ctrl_key(&mut program, 0x26);
            assert_eq!((view(&mut program), header(&mut program), focus().year), (MCMV_DECADE, "2020-2029".to_string(), 2026), "{ptr_size}");
            key(&mut program, 0x28);
            assert_eq!((header(&mut program), focus().year), ("2030-2039".to_string(), 2030), "{ptr_size}: Down, four years");
            key(&mut program, 0x23);
            assert_eq!(focus().year, 2039, "End");
            key(&mut program, 0x24);
            assert_eq!(focus().year, 2030, "{ptr_size}: Home");
            key(&mut program, 0x21);
            assert_eq!((header(&mut program), focus().year), ("2020-2029".to_string(), 2020), "PageUp: a decade");
            // The century: decades; PageDown a century.
            ctrl_key(&mut program, 0x26);
            assert_eq!((view(&mut program), header(&mut program), focus().year), (MCMV_CENTURY, "2000-2099".to_string(), 2020), "{ptr_size}");
            key(&mut program, 0x27);
            assert_eq!(focus().year, 2030);
            ctrl_key(&mut program, 0x22);
            assert_eq!((header(&mut program), focus().year), ("2100-2199".to_string(), 2130), "{ptr_size}: Ctrl+PageDown, as many as shown");
            // Ctrl+Down: in on the 2130s.
            ctrl_key(&mut program, 0x28);
            assert_eq!((view(&mut program), header(&mut program)), (MCMV_DECADE, "2130-2139".to_string()), "{ptr_size}");
            assert_eq!(
                program.take(),
                vec![Seen(VIEWCHANGE, 0, 1, None), Seen(VIEWCHANGE, 1, 0, None), Seen(VIEWCHANGE, 0, 1, None), Seen(VIEWCHANGE, 1, 2, None), Seen(VIEWCHANGE, 2, 3, None), Seen(VIEWCHANGE, 3, 2, None)],
                "{ptr_size}: no selection changes"
            );
            // The selection not shown: the first cell's.
            assert_eq!(focus().year, 2130, "{ptr_size}");
            // The limit: nothing after 2131.
            put_st(&mut program, ST + 16, [2131, 6, 0, 1, 0, 0, 0, 0]);
            send(&ctx, &mut program, mc, MCM_SETRANGE, 2, ST);
            key(&mut program, 0x24);
            key(&mut program, 0x27);
            assert_eq!(focus().year, 2131, "{ptr_size}");
            key(&mut program, 0x27);
            assert_eq!(focus().year, 2131, "{ptr_size}: past the limit");
            key(&mut program, 0x22);
            assert_eq!((header(&mut program), focus().year), ("2130-2139".to_string(), 2131));
        }
    }

    /// MCM_GETCALENDARGRIDINFO's name of a part (MCGIF_NAME), "" when
    /// it fails.
    fn grid_name(ctx: &ApiContext, program: &mut Program, mc: u32, part: u32, calendar: i32, row: i32, col: i32) -> String {
        let (info, name) = (0x7_7900, 0x7_7A80);
        let x64 = program.ptr_size() == 8;
        let layout = &crate::win32::monthcal::MCGRIDINFO;
        program.write_bytes(info, &vec![0; layout.size(x64) as usize]).unwrap();
        let view = crate::win32::x64::View::new(program, layout, info);
        for (field, value) in [(0, layout.size(x64)), (1, part), (2, crate::win32::monthcal::MCGIF_NAME), (3, calendar as u32), (4, row as u32), (5, col as u32), (10, name), (11, 32)] {
            view.set(program, field, value);
        }
        if send(ctx, program, mc, crate::win32::monthcal::MCM_GETCALENDARGRIDINFO, 0, info) == 0 {
            return String::new();
        }
        crate::win32::nt6::read_text(program, name, true)
    }

    /// #633: MCM_GETCALENDARGRIDINFO: a cbSize not MCGRIDINFO's fails;
    /// the control's rectangle and days, a calendar's title, a cell's
    /// day, rectangle, name and whether it is selected; the days' names
    /// (row -1); a row; the arrows; in the year view a month's cell. A
    /// part there is not fails. Both layouts.
    #[test]
    fn a_month_calendar_says_where_its_parts_are() {
        use crate::win32::monthcal::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
            let g = geometry(&ctx, mc, None);
            let x64 = ptr_size == 8;
            assert_eq!(MCGRIDINFO.size(x64), if x64 { 96 } else { 84 });
            let info = 0x7_7900;
            let ask = |program: &mut Program, part: u32, row: i32, col: i32| {
                program.write_bytes(info, &vec![0; MCGRIDINFO.size(x64) as usize]).unwrap();
                let view = crate::win32::x64::View::new(program, &MCGRIDINFO, info);
                for (field, value) in [(0, MCGRIDINFO.size(x64)), (1, part), (2, MCGIF_DATE | MCGIF_RECT), (4, row as u32), (5, col as u32)] {
                    view.set(program, field, value);
                }
                let ok = send(&ctx, program, mc, MCM_GETCALENDARGRIDINFO, 0, info);
                let rect = crate::win32::gdi::read_rect(program, view.at(9)).unwrap();
                (ok, day4(program, view.at(7)), day4(program, view.at(8)), rect, view.get32(program, 6))
            };
            let _ = program.write_u32(info, 12);
            assert_eq!(send(&ctx, &mut program, mc, MCM_GETCALENDARGRIDINFO, 0, info), 0, "{ptr_size}: cbSize");
            let control = ask(&mut program, MCGIP_CALENDARCONTROL, 0, 0);
            assert_eq!((control.0, control.1, control.2, control.3), (1, [2026, 12, 2, 1], [2026, 12, 4, 31], crate::win32::gfx::Rect::new(0, 0, 240, 170)), "{ptr_size}");
            // The third week's Thursday: the 17th, selected.
            let cell = ask(&mut program, MCGIP_CALENDARCELL, 2, 4);
            assert_eq!((cell.0, cell.1, cell.3, cell.4), (1, [2026, 12, 4, 17], g.day_cell(0, 2, 4), 1), "{ptr_size}");
            assert_eq!(ask(&mut program, MCGIP_CALENDARCELL, 2, 3).4, 0, "not selected");
            assert_eq!(grid_name(&ctx, &mut program, mc, MCGIP_CALENDARCELL, 0, 2, 4), "17");
            assert_eq!(grid_name(&ctx, &mut program, mc, MCGIP_CALENDARCELL, 0, -1, 0), "Su", "{ptr_size}: the days' names");
            let row = ask(&mut program, MCGIP_CALENDARROW, 0, 0);
            assert_eq!((row.1, row.2), ([2026, 11, 0, 29], [2026, 12, 6, 5]), "{ptr_size}: the first week");
            assert_eq!(ask(&mut program, MCGIP_NEXT, 0, 0).3, g.next_button());
            assert_eq!(ask(&mut program, MCGIP_CALENDARCELL, 6, 0).0, 0, "{ptr_size}: no seventh week");
            assert_eq!(ask(&mut program, MCGIP_CALENDARROW, 0, 0).0, 1);
            assert_eq!(grid_name(&ctx, &mut program, mc, MCGIP_CALENDAR, 1, 0, 0), "", "no second calendar");
            send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_YEAR);
            let march = ask(&mut program, MCGIP_CALENDARCELL, 0, 2);
            assert_eq!((march.1, march.2, march.3, march.4), ([2026, 3, 0, 1], [2026, 3, 2, 31], g.view_cell(0, 2), 0), "{ptr_size}");
            assert_eq!(ask(&mut program, MCGIP_CALENDARCELL, 2, 3).4, 1, "December selected");
            assert_eq!(grid_name(&ctx, &mut program, mc, MCGIP_CALENDARCELL, 0, 0, 2), "Mar", "{ptr_size}");
        }
    }

    // ── The list view's header notifications (#636) ──

    /// #636: the header's notifications a list hands on to its parent
    /// and those it keeps, as Windows' list does (Wine's listview test
    /// test_header_notification2): HDN_ITEMCHANGING, ITEMCHANGED,
    /// ITEMCLICK, TRACK, ENDTRACK, ENDDRAG, FILTERCHANGE go on;
    /// BEGINTRACK, ITEMDBLCLICK, BEGINFILTEREDIT, ENDFILTEREDIT,
    /// ITEMKEYDOWN and ITEMSTATEICONCLICK do not; BEGINDRAG is refused
    /// (1) without LVS_EX_HEADERDRAGDROP. Both layouts.
    #[test]
    fn a_list_hands_on_some_header_notifications() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["One"]);
            let header = header_of(&ctx, list);
            program.take();
            let block = 0x7_7E00;
            let notify = |program: &mut Program, code: u32| {
                program.write_bytes(block, &vec![0; 64]).unwrap();
                let view = crate::win32::x64::View::new(program, &NMHEADER, block);
                view.set(program, 0, header);
                view.set(program, 2, code);
                header_notification(&ctx, program, list, block)
            };
            for code in [HDN_ITEMCHANGINGW, HDN_ITEMCHANGEDW, HDN_TRACKW, HDN_ENDTRACKW, HDN_ENDDRAG, HDN_FILTERCHANGE] {
                notify(&mut program, code);
                let seen: Vec<i32> = program.take().iter().map(|s| s.0).collect();
                assert_eq!(seen, vec![ansi_code(code) as i32], "{ptr_size}: {}", code as i32);
            }
            notify(&mut program, HDN_ITEMCLICKW);
            assert_eq!(program.take().iter().map(|s| s.0).collect::<Vec<_>>(), vec![-108, -302], "{ptr_size}: LVN_COLUMNCLICK, then it");
            for code in [HDN_BEGINTRACKW, HDN_ITEMDBLCLICKW, HDN_BEGINFILTEREDIT, HDN_ENDFILTEREDIT, HDN_ITEMKEYDOWN, HDN_ITEMSTATEICONCLICK] {
                assert_eq!(notify(&mut program, code), 0);
                assert_eq!(program.take(), vec![], "{ptr_size}: {} kept", code as i32);
            }
            assert_eq!(notify(&mut program, HDN_BEGINDRAG), 1, "{ptr_size}");
            assert_eq!(program.take(), vec![]);
        }
    }

    /// #636: with LVS_EX_CHECKBOXES a click on the first column's header
    /// checkbox (HDF_CHECKBOX) ticks every row (LVN_ITEMCHANGED each) and
    /// the checkbox (HDF_CHECKED, its HDN_ITEMCHANGING and ITEMCHANGED
    /// handed on); again, unticks them all. Without LVS_EX_CHECKBOXES
    /// nothing changes. Both layouts.
    #[test]
    fn a_lists_header_checkbox_ticks_every_row() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
            let header = header_of(&ctx, list);
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= HDS_CHECKBOXES;
            with_header(&ctx, header, |hd| hd.items[0].fmt |= HDF_CHECKBOX);
            let h = ListFont::of(&ctx, list).header_height();
            let check = checkbox_rect(crate::win32::gfx::Rect::new(0, 0, 100, h));
            let (cx, cy) = (check.left + 6, check.top + 6);
            let states = |program: &mut Program| (0..2).map(|i| listview_proc(&ctx, program, list, 0x102C, i, LVIS_STATEIMAGEMASK)).collect::<Vec<_>>();
            program.take();
            send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
            assert_eq!(with_header(&ctx, header, |hd| hd.items[0].fmt) & HDF_CHECKED, 0, "{ptr_size}: no LVS_EX_CHECKBOXES");
            assert_eq!(program.take(), vec![]);
            listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
            program.seen.clear();
            send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
            assert_eq!(states(&mut program), vec![0x2000, 0x2000], "{ptr_size}: ticked");
            assert_eq!(with_header(&ctx, header, |hd| hd.items[0].fmt) & HDF_CHECKED, HDF_CHECKED);
            let changed: Vec<i32> = program.seen.iter().filter(|s| s.0 == LVN_ITEMCHANGED as i32).map(|s| s.1).collect();
            assert_eq!(changed, vec![0, 1], "{ptr_size}");
            let fmt = (HDF_STRING | HDF_CHECKBOX | HDF_CHECKED) as i32;
            assert_eq!(program.take(), vec![Seen(-300, 0, fmt, None), Seen(-301, 0, fmt, None)], "{ptr_size}");
            send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
            assert_eq!(states(&mut program), vec![0x1000, 0x1000], "{ptr_size}: unticked");
            assert_eq!(with_header(&ctx, header, |hd| hd.items[0].fmt) & HDF_CHECKED, 0);
        }
    }

    /// #881 (Windows Server 2022 and 2025, windows-oracle run 50393678413
    /// of scripts/windows-oracle/frame883.c): a report list view's scroll
    /// bars are its window's own. 150 x 100 with WS_EX_CLIENTEDGE and a
    /// column 100 wide, Windows fits 4 rows of 16 under a header of 19:
    /// with 4 rows the style is 50000001 and the client 146 x 96, with 5
    /// 50200001 and 129 x 96, SB_VERT 0..4 page 4; a column 300 wide adds
    /// WS_HSCROLL (client 129 x 79, SB_HORZ 0..299 page 129, a line 6
    /// pixels, a page 129), 130 wide too and 129 wide not; no rows, no
    /// bar; LVS_NOSCROLL, never; WS_VSCROLL | WS_HSCROLL it was made with
    /// go while nothing needs them.
    #[test]
    fn a_report_lists_scroll_bars_are_its_windows_own() {
        const ORACLE: &str = include_str!("../../../otw-win32-core/src/win32/testdata/frame883-windows.txt");
        for line in [
            "  4 rows: style 50000001, client 146 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..3 page 4 pos 0, bar 0 x 0 thumb 0..0 state 8000\n",
            "  5 rows: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..4 page 4 pos 0, bar 17 x 96 thumb 17..67 state 0\n",
            "  after SB_LINEDOWN: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 4 pos 1,",
            "  after SB_PAGEDOWN: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 4 pos 5,",
            "  after SB_BOTTOM: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 4 pos 26,",
            "  column 300 wide: style 50300001, client 129 x 79 at 2,2; SB_HORZ 1: 0..299 page 129 pos 0, bar 129 x 17 thumb 17..58 state 0; SB_VERT 1: 0..29 page 3 pos 0,",
            "  after SB_LINERIGHT: style 50300001, client 129 x 79 at 2,2; SB_HORZ 1: 0..299 page 129 pos 6,",
            "  after SB_PAGERIGHT: style 50300001, client 129 x 79 at 2,2; SB_HORZ 1: 0..299 page 129 pos 135,",
            "  column 129 wide: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..128 page 129 pos 0, bar 0 x 0",
            "  column 130 wide: style 50300001, client 129 x 79 at 2,2; SB_HORZ 1: 0..129 page 129 pos 0, bar 129 x 17",
            "  no rows: style 50000001, client 146 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..0 page 1 pos 0, bar 0 x 0",
            "  LVS_NOSCROLL, 30 rows: style 50002001, client 146 x 96 at 2,2; SB_HORZ 0:",
            "  made with WS_VSCROLL | WS_HSCROLL, empty: style 50000001, client 146 x 96 at 2,2;",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let (ctx, mut program, _) = program_list(4, LVS_REPORT);
        let list_of = |program: &mut Program, style: u32| {
            let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | LVS_REPORT | style, ex_style: user::WS_EX_CLIENTEDGE, parent: PARENT, x: 10, y: 10, width: 150, height: 100, ..Default::default() };
            user::create_window(&ctx, program, params)
        };
        let list = list_of(&mut program, 0);
        let bars = |list: u32| ctx.shared.borrow().gui.window(list).unwrap().style & (user::WS_VSCROLL | user::WS_HSCROLL);
        let scroll = |list: u32, bar: usize| ctx.shared.borrow().gui.window(list).unwrap().scroll[bar];
        let rows = |program: &mut Program, list: u32, from: u32, to: u32| {
            for index in from..to {
                insert_item(&ctx, program, list, Some("row"), index, 0, 0);
            }
        };
        fill(&ctx, &mut program, list, &[("name", 100)], &[]);
        let (header, row) = (header_height(&ctx, list), row_height(&ctx, list));
        let fit = (96 - header) / row;
        assert_eq!((bars(list), client_size(&ctx, list)), (0, (146, 96)), "empty");
        assert_eq!((scroll(list, 1), scroll(list, 0)), ((0, 0, 0, 1), (0, 99, 0, 100)));
        // As many rows as fit: no bar. One more: the bar, outside the
        // client area, at once.
        rows(&mut program, list, 0, fit as u32);
        assert_eq!((bars(list), client_size(&ctx, list), scroll(list, 1)), (0, (146, 96), (0, fit - 1, 0, fit as u32)));
        rows(&mut program, list, fit as u32, fit as u32 + 1);
        assert_eq!((bars(list), client_size(&ctx, list), scroll(list, 1)), (user::WS_VSCROLL, (129, 96), (0, fit, 0, fit as u32)));
        rows(&mut program, list, fit as u32 + 1, 30);
        assert_eq!(scroll(list, 1), (0, 29, 0, fit as u32));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1028, 0, 0), fit as u32, "LVM_GETCOUNTPERPAGE");
        // The bar is the window's: the hit test's, GetScrollBarInfo's,
        // and the header is as wide as the client area beside it.
        {
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(list).unwrap();
            assert_eq!(user::nc_hit_test(window, 150 - 2 - 8, 50), user::HTVSCROLL);
            assert_eq!(user::nc_hit_test(window, 2 + 128, 50), user::HTCLIENT);
            let header = shared.gui.window(header_of(&ctx, list)).unwrap();
            assert_eq!((header.x, header.width), (0, 129));
        }
        let info = 0x7_0000;
        program.write_u32(info, 60).unwrap();
        assert_eq!(crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", &crate::kernel::pe::ImportName::ByName("GetScrollBarInfo".into()), &[list, 0xFFFF_FFFB, info], 0).unwrap().value, 1);
        let field = |program: &mut Program, at: u32| program.read_u32(info + at).unwrap() as i32;
        assert_eq!((field(&mut program, 12) - field(&mut program, 4), field(&mut program, 16) - field(&mut program, 8), field(&mut program, 20), field(&mut program, 32)), (17, 96, 17, 0), "17 x 96, its line button 17, there");
        // WM_VSCROLL scrolls by rows and pages; the position is the top row.
        let top = |program: &mut Program| listview_proc(&ctx, program, list, 0x1027, 0, 0) as i32;
        listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
        assert_eq!((top(&mut program), scroll(list, 1).2), (1, 1), "SB_LINEDOWN");
        listview_proc(&ctx, &mut program, list, 0x0115, 3, 0);
        assert_eq!((top(&mut program), scroll(list, 1).2), (1 + fit, 1 + fit), "SB_PAGEDOWN");
        listview_proc(&ctx, &mut program, list, 0x0115, 7, 0);
        assert_eq!((top(&mut program), scroll(list, 1).2), (30 - fit, 30 - fit), "SB_BOTTOM");
        listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
        assert_eq!(top(&mut program), 0, "SB_TOP");
        // A column wider than the client area: the horizontal bar, which
        // takes 17 pixels of the rows' room.
        listview_proc(&ctx, &mut program, list, 0x101E, 0, 300);
        assert_eq!((bars(list), client_size(&ctx, list)), (user::WS_VSCROLL | user::WS_HSCROLL, (129, 79)));
        assert_eq!((scroll(list, 0), scroll(list, 1)), ((0, 299, 0, 129), (0, 29, 0, ((79 - header) / row) as u32)));
        listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
        assert_eq!(scroll(list, 0).2, 6, "SB_LINERIGHT");
        listview_proc(&ctx, &mut program, list, 0x0114, 3, 0);
        assert_eq!(scroll(list, 0).2, 135, "SB_PAGERIGHT");
        // The rows and the header are that far to the left.
        let rect = 0x7_0100;
        program.write_u32(rect, 0).unwrap();
        listview_proc(&ctx, &mut program, list, 0x100E, 0, rect);
        assert_eq!((program.read_u32(rect).unwrap() as i32, program.read_u32(rect + 8).unwrap() as i32), (-135, 300 - 135), "LVM_GETITEMRECT");
        {
            let shared = ctx.shared.borrow();
            let header = shared.gui.window(header_of(&ctx, list)).unwrap();
            assert_eq!((header.x, header.width), (-135, 129 + 135));
        }
        listview_proc(&ctx, &mut program, list, 0x0114, 7, 0);
        assert_eq!(scroll(list, 0).2, 300 - 129, "SB_RIGHT: the last page");
        listview_proc(&ctx, &mut program, list, 0x101E, 0, 129);
        assert_eq!((bars(list), scroll(list, 0)), (user::WS_VSCROLL, (0, 128, 0, 129)), "as wide as the client: no bar, back at the left");
        listview_proc(&ctx, &mut program, list, 0x101E, 0, 130);
        assert_eq!((bars(list), scroll(list, 0)), (user::WS_VSCROLL | user::WS_HSCROLL, (0, 129, 0, 129)));
        listview_proc(&ctx, &mut program, list, 0x101E, 0, 100);
        // A taller window fits them all; no rows need no bar.
        user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 4 + header + 30 * row, 0x14);
        assert_eq!((bars(list), client_size(&ctx, list).0), (0, 146), "made tall enough");
        user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 100, 0x14);
        assert_eq!(bars(list), user::WS_VSCROLL);
        listview_proc(&ctx, &mut program, list, 0x1009, 0, 0);
        assert_eq!((bars(list), client_size(&ctx, list), scroll(list, 1)), (0, (146, 96), (0, 0, 0, 1)), "LVM_DELETEALLITEMS");
        // LVS_NOSCROLL: never a bar.
        let plain = list_of(&mut program, 0x2000);
        fill(&ctx, &mut program, plain, &[("name", 300)], &[]);
        rows(&mut program, plain, 0, 30);
        assert_eq!((bars(plain), client_size(&ctx, plain)), (0, (146, 96)));
        // The bars it was made with go while nothing needs them.
        let made = list_of(&mut program, user::WS_VSCROLL | user::WS_HSCROLL);
        assert_eq!((bars(made), client_size(&ctx, made)), (0, (146, 96)));
    }

    /// A list view 150 x 100 with WS_EX_CLIENTEDGE, as the Windows
    /// measurements of #881 and #898 make them.
    fn small_list(ctx: &ApiContext, program: &mut Program, style: u32) -> u32 {
        let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | style, ex_style: user::WS_EX_CLIENTEDGE, parent: PARENT, x: 10, y: 10, width: 150, height: 100, ..Default::default() };
        user::create_window(ctx, program, params)
    }

    /// Its window's scroll bar styles, and a bar (0 across, 1 down).
    fn list_bars(ctx: &ApiContext, list: u32) -> u32 {
        ctx.shared.borrow().gui.window(list).unwrap().style & (user::WS_VSCROLL | user::WS_HSCROLL)
    }

    fn list_bar(ctx: &ApiContext, list: u32, bar: usize) -> (i32, i32, i32, u32) {
        ctx.shared.borrow().gui.window(list).unwrap().scroll[bar]
    }

    /// How a list, small-icon or large-icon view lays its items out now.
    fn icons_of(ctx: &ApiContext, list: u32) -> IconLayout {
        let view = view_of(ctx, list);
        let font = ListFont::of(ctx, list);
        let widest = [icon_widest(ctx, list, view, &font)];
        IconLayout::of(ctx, list, view, &font, &widest)
    }

    /// A notch of the wheel, down (-1) or up (1).
    fn wheel(ctx: &ApiContext, program: &mut Program, list: u32, notches: i16) {
        listview_proc(ctx, program, list, 0x020A, u32::from((notches * 120) as u16) << 16, 0);
    }

    /// The thumb of a list's bar dragged to `to`: what the tracker does
    /// (`user::scroll_track`), the bar's track position set while it
    /// sends SB_THUMBTRACK with it.
    fn drag_thumb(ctx: &ApiContext, program: &mut Program, list: u32, vertical: bool, to: i32) {
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll_track[vertical as usize] = Some(to);
        listview_proc(ctx, program, list, if vertical { 0x0115 } else { 0x0114 }, 5 | (to as u32) << 16, 0);
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll_track[vertical as usize] = None;
    }

    /// #898 (Windows Server 2022 and 2025, windows-oracle run
    /// 50468784227 of scripts/windows-oracle/wrap897.c): a list view
    /// (LVS_LIST) scrolls across, by columns, and its bar is its
    /// window's. 150 x 100 with WS_EX_CLIENTEDGE and labels 96 wide,
    /// Windows fits 4 rows of 16 above where the bar goes (so with 4
    /// items too, which have no bar): 5 items make a second column and
    /// the style 50100003, the client 146 x 79, SB_HORZ 0..1 page 1; 30
    /// items 0..7. A line is a column, a page the columns that fit
    /// whole; the thumb goes where the bar's track position says, not
    /// the message; WM_VSCROLL does nothing; a notch of the wheel is a
    /// column; LVM_ENSUREVISIBLE scrolls the least; LVM_SCROLL takes a
    /// part of a column for a whole one; after the program's own
    /// SetScrollInfo the list moves by what the bar does (its pos 3,
    /// then SB_LINERIGHT: pos 4 and the second column first, then
    /// SB_LEFT: pos 0); LVS_NOSCROLL has no bar.
    #[test]
    fn a_list_views_columns_scroll_under_its_windows_own_bar() {
        const ORACLE: &str = include_str!("../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
        for line in [
            "  4 items: style 50000003, client 146 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
            "  5 items: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..1 page 1 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
            "  5 items: count 5, per page 4, top index 0, spacing 43 x 43 (small 96 x 16), origin 0: 0,0, view rect 1: 2147483647 0 0 0; item 0: bounds 0 0 96 16 icon 0 0 0 16 label 0 0 96 16; item 1: bounds 0 16 96 32; item 4: bounds 96 0 192 16\n",
            "  30 items: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
            "   WM_HSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 1, track pos 1, top index 4, origin 0,0\n",
            "   WM_HSCROLL code 3, the message's position 0; the bar's pos 1, track pos 1; after it pos 2, track pos 2, top index 8, origin 0,0\n",
            "   WM_HSCROLL code 5, the message's position 5; the bar's pos 2, track pos 2; after it pos 2, track pos 2, top index 8, origin 0,0\n",
            "   WM_HSCROLL code 4, the message's position 5; the bar's pos 2, track pos 2; after it pos 2, track pos 2, top index 8, origin 0,0\n",
            "   WM_HSCROLL code 7, the message's position 0; the bar's pos 2, track pos 2; after it pos 7, track pos 7, top index 28, origin 0,0\n",
            "   WM_HSCROLL code 2, the message's position 0; the bar's pos 7, track pos 7; after it pos 6, track pos 6, top index 24, origin 0,0\n",
            "   WM_VSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 0, track pos 0, top index 4, origin 0,0\n",
            "  after LVM_ENSUREVISIBLE 29: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 7;",
            "  after LVM_ENSUREVISIBLE 13: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 3;",
            "  after LVM_SCROLL 100,0: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 2;",
            "  after LVM_SCROLL 1,0: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 3;",
            "  after a wheel notch down: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 1;",
            "  after SetScrollInfo(SB_HORZ, pos 3) by the program: count 30, per page 4, top index 0,",
            "  then SB_LINERIGHT: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 4;",
            "  then SB_LINERIGHT: count 30, per page 4, top index 4,",
            "  then SB_LEFT: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 0;",
            "   WM_HSCROLL code 5, the message's position 3; the bar's pos 1, track pos 3; after it pos 3, track pos 3,",
            "  300 x 100: style 50100003, client 296 x 79 at 2,2; SB_HORZ 1: 0..7 page 3 pos 0;",
            "  150 x 200: style 50100003, client 146 x 179 at 2,2; SB_HORZ 1: 0..2 page 1 pos 0;",
            "  LVS_NOSCROLL, 30 items: style 50002003, client 146 x 96 at 2,2; SB_HORZ 0:",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let (ctx, mut program, _) = program_list(4, LVS_LIST);
        let list = small_list(&ctx, &mut program, LVS_LIST);
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)), "empty");
        insert_item(&ctx, &mut program, list, Some("item"), 0, 0, 0);
        let cell = icons_of(&ctx, list).cell;
        // The rows of a column: what fits above the bar's place, though
        // the bar is not there. The columns that fit whole: a page.
        let rows = 79 / cell.1;
        let page = 146 / cell.0;
        let step = page.max(1);
        assert!(rows > 1 && rows < 96 / cell.1 + 1 && rows * step < 20, "{cell:?}");
        // As many as its columns hold: no bar. One more: the bar.
        for index in 1..rows * step {
            insert_item(&ctx, &mut program, list, Some("item"), index as u32, 0, 0);
        }
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)));
        let place = |index: usize| {
            let cell = icons_of(&ctx, list).cell_of(index);
            (cell.left, cell.top)
        };
        assert_eq!(place(rows as usize - 1), (0, (rows - 1) * cell.1), "the last of the first column");
        if step == 1 {
            insert_item(&ctx, &mut program, list, Some("item"), rows as u32, 0, 0);
            assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 0)), (user::WS_HSCROLL, (146, 79), (0, 1, 0, page as u32)));
            assert_eq!(place(rows as usize), (cell.0, 0), "the first of the second column");
        }
        let count = listview_proc(&ctx, &mut program, list, 0x1004, 0, 0);
        for index in count..30 {
            insert_item(&ctx, &mut program, list, Some("item"), index, 0, 0);
        }
        let columns = (30 + rows - 1) / rows;
        let last = columns - step;
        assert!(last >= 4, "{columns} columns, {page} to a page");
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (user::WS_HSCROLL, (146, 79)));
        assert_eq!((list_bar(&ctx, list, 0), list_bar(&ctx, list, 1)), ((0, columns - 1, 0, page as u32), (0, 0, 0, 0)));
        // The bar's arrows and track: a column, a page.
        let pos = || list_bar(&ctx, list, 0).2;
        let top = |program: &mut Program| listview_proc(&ctx, program, list, 0x1027, 0, 0) as i32;
        listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
        assert_eq!((pos(), top(&mut program), place(0)), (1, rows, (-cell.0, 0)), "SB_LINERIGHT");
        listview_proc(&ctx, &mut program, list, 0x0114, 3, 0);
        assert_eq!((pos(), top(&mut program)), (1 + step, (1 + step) * rows), "SB_PAGERIGHT");
        // (The thumb, with nobody dragging it: the bar's track position
        // is its position, whatever the message says.)
        listview_proc(&ctx, &mut program, list, 0x0114, 5 | 5 << 16, 0);
        listview_proc(&ctx, &mut program, list, 0x0114, 4 | 5 << 16, 0);
        assert_eq!(pos(), 1 + step, "SB_THUMBTRACK and SB_THUMBPOSITION 5 of nobody's drag");
        listview_proc(&ctx, &mut program, list, 0x0114, 7, 0);
        assert_eq!((pos(), top(&mut program), place(29).0), (last, last * rows, (columns - 1 - last) * cell.0), "SB_RIGHT");
        listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
        assert_eq!(pos(), last, "at the end");
        listview_proc(&ctx, &mut program, list, 0x0114, 2, 0);
        assert_eq!(pos(), last - step, "SB_PAGELEFT");
        listview_proc(&ctx, &mut program, list, 0x0114, 0, 0);
        assert_eq!(pos(), last - step - 1, "SB_LINELEFT");
        listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
        assert_eq!((pos(), top(&mut program), place(0)), (0, 0, (0, 0)), "SB_LEFT");
        listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
        assert_eq!((pos(), top(&mut program), list_bar(&ctx, list, 1)), (0, 0, (0, 0, 0, 0)), "WM_VSCROLL");
        // The thumb dragged: to the bar's track position.
        drag_thumb(&ctx, &mut program, list, false, 3);
        assert_eq!((pos(), top(&mut program)), (3, 3 * rows));
        // LVM_ENSUREVISIBLE: by the least that shows the item's column.
        listview_proc(&ctx, &mut program, list, 0x1013, 29, 0);
        assert_eq!(pos(), last, "the last item");
        listview_proc(&ctx, &mut program, list, 0x1013, 13, 0);
        assert_eq!(pos(), (13 / rows).min(last), "one before: its column first");
        listview_proc(&ctx, &mut program, list, 0x1013, 0, 0);
        assert_eq!(pos(), 0);
        // LVM_SCROLL: pixels, a part of a column a whole one.
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1014, cell.0 as u32 + 4, 0), 1);
        assert_eq!(pos(), 2);
        listview_proc(&ctx, &mut program, list, 0x1014, 1, 0);
        assert_eq!(pos(), 3);
        listview_proc(&ctx, &mut program, list, 0x1014, -cell.0 as u32, 0);
        assert_eq!(pos(), 2);
        listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
        // The wheel: a column a notch.
        wheel(&ctx, &mut program, list, -1);
        assert_eq!((pos(), top(&mut program)), (1, rows));
        wheel(&ctx, &mut program, list, 1);
        assert_eq!((pos(), top(&mut program)), (0, 0));
        // The program's own SetScrollInfo stays, and the list where it
        // was; then both move by a line from where each is.
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[0].2 = 3;
        listview_proc(&ctx, &mut program, list, 0x1004, 0, 0);
        user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 100, 0x14);
        assert_eq!((pos(), top(&mut program)), (3, 0), "not put back");
        listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
        assert_eq!((pos(), top(&mut program)), (4, rows), "SB_LINERIGHT");
        listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
        assert_eq!((pos(), top(&mut program)), (0, 0), "SB_LEFT");
        // Wider: more columns to a page. Higher: more rows to a column.
        user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 300, 100, 0x14);
        assert_eq!((client_size(&ctx, list), list_bar(&ctx, list, 0)), ((296, 79), (0, columns - 1, 0, (296 / cell.0) as u32)));
        user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 200, 0x14);
        let rows = 179 / cell.1;
        assert_eq!((client_size(&ctx, list), list_bar(&ctx, list, 0)), ((146, 179), (0, (30 + rows - 1) / rows - 1, 0, page as u32)));
        // No items: no bar. LVS_NOSCROLL: never one.
        listview_proc(&ctx, &mut program, list, 0x1009, 0, 0);
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 196)));
        let plain = small_list(&ctx, &mut program, LVS_LIST | LVS_NOSCROLL);
        for index in 0..30 {
            insert_item(&ctx, &mut program, plain, Some("item"), index, 0, 0);
        }
        assert_eq!((list_bars(&ctx, plain), client_size(&ctx, plain)), (0, (146, 96)));
    }

    /// #898 (the same run): large and small icons scroll down, by
    /// pixels, and their bar is their window's. 150 x 100 with
    /// WS_EX_CLIENTEDGE on Windows, 6 large icons (three to a row of 43)
    /// have no bar and 7 the style 50200000, the client 129 x 96 and
    /// SB_VERT 0..110 page 96: to a pixel past the last item's bottom,
    /// which is 2 under its label's; 5 small icons 16 high none and 6
    /// 0..97. A line is 21 pixels (half the large icons' spacing, in
    /// both views), a page the client's height; the thumb goes where
    /// the bar's track position says; a notch of the wheel is 3 lines,
    /// fewer where a page has not that many (42 with a page of 79);
    /// LVM_ENSUREVISIBLE puts the last item's bottom on the client's and
    /// one above it at the top; LVM_SCROLL is pixels; LVM_GETORIGIN says
    /// how far down; after the program's own SetScrollInfo (pos 50) a
    /// line down gives 71 with the view 21 down.
    #[test]
    fn small_icons_scroll_under_their_windows_own_bar() {
        const ORACLE: &str = include_str!("../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
        for line in [
            "  6 items: style 50000000, client 146 x 96 at 2,2; SB_HORZ 0: 0..0 page 0 pos 0; SB_VERT 0: 0..0 page 0 pos 0\n",
            "  7 items: style 50200000, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..110 page 96 pos 0\n",
            "   WM_VSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 21, track pos 21, top index 0, origin 0,21\n",
            "   WM_VSCROLL code 3, the message's position 0; the bar's pos 21, track pos 21; after it pos 100, track pos 100, top index 0, origin 0,100\n",
            "   WM_VSCROLL code 5, the message's position 200; the bar's pos 100, track pos 100; after it pos 100, track pos 100, top index 0, origin 0,100\n",
            "   WM_VSCROLL code 7, the message's position 0; the bar's pos 100, track pos 100; after it pos 333, track pos 333, top index 0, origin 0,333\n",
            "   WM_VSCROLL code 0, the message's position 0; the bar's pos 333, track pos 333; after it pos 312, track pos 312, top index 0, origin 0,312\n",
            "   WM_VSCROLL code 2, the message's position 0; the bar's pos 312, track pos 312; after it pos 233, track pos 233, top index 0, origin 0,233\n",
            "  after LVM_ENSUREVISIBLE 29: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 331\n",
            "  after LVM_ENSUREVISIBLE 13: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 172\n",
            "  after LVM_SCROLL 0,40: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 40\n",
            "  after a wheel notch down: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 42\n",
            "  after SetScrollInfo(SB_VERT, pos 50) by the program: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 50\n",
            "  then SB_LINEDOWN: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 71\n",
            "   WM_VSCROLL code 5, the message's position 178; the bar's pos 0, track pos 178; after it pos 178, track pos 178,",
            "  no items: style 50000000, client 146 x 96 at 2,2; SB_HORZ 0:",
            "  LVS_NOSCROLL, 30 items: style 50002000, client 146 x 96 at 2,2; SB_HORZ 0:",
            "  5 items: style 50000002, client 146 x 96 at 2,2; SB_HORZ 0: 0..0 page 0 pos 0; SB_VERT 0: 0..0 page 0 pos 0\n",
            "  6 items: style 50200002, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..97 page 96 pos 0\n",
            "  30 items: style 50200002, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..481 page 96 pos 0\n",
            "   WM_VSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 21, track pos 21, top index 0, origin 0,21\n",
            "  after a wheel notch down: style 50200002, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..481 page 96 pos 63\n",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        // (Large icons: `large_icons_scroll_both_ways_and_keep_their_places`.)
        for view in [LVS_SMALLICON] {
            let (ctx, mut program, _) = program_list(4, view);
            let list = small_list(&ctx, &mut program, view);
            assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)), "empty");
            insert_item(&ctx, &mut program, list, Some("item"), 0, 0, 0);
            let cell = icons_of(&ctx, list).cell;
            // An item's height, and the items of a row without the bar
            // and beside it.
            let item = cell.1;
            let (wide, narrow) = ((146 / cell.0).max(1), (129 / cell.0).max(1));
            let height = |count: i32, across: i32| ((count + across - 1) / across - 1) * cell.1 + item + 2;
            // While they end inside the client area: no bar.
            let mut count = 1;
            while height(count + 1, wide) <= 96 {
                insert_item(&ctx, &mut program, list, Some("item"), count as u32, 0, 0);
                count += 1;
                assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)), "view {view}, {count} items");
            }
            insert_item(&ctx, &mut program, list, Some("item"), count as u32, 0, 0);
            count += 1;
            assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (user::WS_VSCROLL, (129, 96)), "view {view}, {count} items");
            // (The horizontal bar, never shown: 0..100, no page, #978.)
            assert_eq!((list_bar(&ctx, list, 1), list_bar(&ctx, list, 0)), ((0, height(count, narrow) - 1, 0, 96), (0, 100, 0, 0)), "view {view}");
            for index in count..30 {
                insert_item(&ctx, &mut program, list, Some("item"), index as u32, 0, 0);
            }
            let content = height(30, narrow);
            let last = content - 96;
            assert!(last > 160, "view {view}: {content}");
            assert_eq!(list_bar(&ctx, list, 1), (0, content - 1, 0, 96), "view {view}");
            let pos = || list_bar(&ctx, list, 1).2;
            // LVM_GETORIGIN, and where the first item is.
            let origin = |program: &mut Program| {
                assert_eq!(listview_proc(&ctx, program, list, 0x1029, 0, 0x7_0000), 1);
                (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32, icons_of(&ctx, list).cell_of(0).top)
            };
            let down = |by: i32| (0, by, -by);
            const ICON_LINE: i32 = 21;
            assert_eq!(icon_line(&ctx, list), (ICON_LINE, ICON_LINE), "half the spacing of large icons");
            listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
            assert_eq!((pos(), origin(&mut program)), (ICON_LINE, down(ICON_LINE)), "SB_LINEDOWN, view {view}");
            listview_proc(&ctx, &mut program, list, 0x0115, 3, 0);
            assert_eq!((pos(), origin(&mut program)), (ICON_LINE + 96, down(ICON_LINE + 96)), "SB_PAGEDOWN");
            listview_proc(&ctx, &mut program, list, 0x0115, 5 | 200 << 16, 0);
            listview_proc(&ctx, &mut program, list, 0x0115, 4 | 200 << 16, 0);
            assert_eq!(pos(), ICON_LINE + 96, "SB_THUMBTRACK and SB_THUMBPOSITION 200 of nobody's drag");
            listview_proc(&ctx, &mut program, list, 0x0115, 7, 0);
            assert_eq!((pos(), origin(&mut program)), (last, down(last)), "SB_BOTTOM");
            listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
            assert_eq!(pos(), last, "at the end");
            listview_proc(&ctx, &mut program, list, 0x0115, 0, 0);
            assert_eq!(pos(), last - ICON_LINE, "SB_LINEUP");
            listview_proc(&ctx, &mut program, list, 0x0115, 2, 0);
            assert_eq!(pos(), last - ICON_LINE - 96, "SB_PAGEUP");
            listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
            assert_eq!((pos(), origin(&mut program)), (0, down(0)), "SB_TOP");
            // The horizontal bar, never shown, scrolls by its range of
            // 0..100 (#978), and back.
            listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
            assert_eq!((pos(), origin(&mut program), list_bar(&ctx, list, 0)), (0, (ICON_LINE, 0, 0), (0, 100, ICON_LINE, 0)), "WM_HSCROLL");
            listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
            assert_eq!((origin(&mut program), list_bar(&ctx, list, 0)), (down(0), (0, 100, 0, 0)), "SB_LEFT");
            // The thumb dragged: to the bar's track position.
            drag_thumb(&ctx, &mut program, list, true, 150);
            assert_eq!((pos(), origin(&mut program)), (150, down(150)));
            // LVM_ENSUREVISIBLE: the last item's bottom on the client's,
            // one above's top on its top.
            let row_of = |index: i32| index / narrow * cell.1;
            listview_proc(&ctx, &mut program, list, 0x1013, 29, 0);
            assert_eq!(pos(), row_of(29) + item - 96, "view {view}");
            assert_eq!(pos(), last - 2);
            listview_proc(&ctx, &mut program, list, 0x1013, 3, 0);
            assert_eq!(pos(), row_of(3), "view {view}");
            listview_proc(&ctx, &mut program, list, 0x1013, 0, 0);
            assert_eq!(pos(), 0);
            // LVM_SCROLL: pixels.
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1014, 0, 40), 1);
            assert_eq!((pos(), origin(&mut program)), (40, down(40)));
            listview_proc(&ctx, &mut program, list, 0x1014, 0, -40i32 as u32);
            // The wheel: three lines a notch.
            wheel(&ctx, &mut program, list, -1);
            assert_eq!(pos(), (96 / ICON_LINE - 1).clamp(1, 3) * ICON_LINE);
            wheel(&ctx, &mut program, list, 1);
            assert_eq!(pos(), 0);
            // The program's own SetScrollInfo stays, and the view where
            // it was; a line down moves both from where each is.
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[1].2 = 50;
            listview_proc(&ctx, &mut program, list, 0x1004, 0, 0);
            user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 100, 0x14);
            assert_eq!((pos(), origin(&mut program)), (50, down(0)), "not put back");
            listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
            assert_eq!((pos(), origin(&mut program)), (50 + ICON_LINE, down(ICON_LINE)), "SB_LINEDOWN");
            listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
            assert_eq!((pos(), origin(&mut program)), (0, down(-50)), "SB_TOP: the view 50 above its items (#927)");
            listview_proc(&ctx, &mut program, list, 0x1014, 0, 50);
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[1].2 = 0;
            listview_proc(&ctx, &mut program, list, 0x1004, 0, 0);
            assert_eq!((pos(), origin(&mut program)), (0, down(0)));
            // The items drawn are the ones scrolled to: the first is
            // above the client area, and found where it is.
            listview_proc(&ctx, &mut program, list, 0x0115, 7, 0);
            assert!(icons_of(&ctx, list).cell_of(0).bottom < 0);
            assert_eq!(icon_item_at(&ctx, &mut program, list, view, 5, 96 - 2 - item / 2), Some(29 / narrow as usize * narrow as usize), "view {view}");
            // No items: no bar. LVS_NOSCROLL: never one.
            listview_proc(&ctx, &mut program, list, 0x1009, 0, 0);
            assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 1).2), (0, (146, 96), 0));
            let plain = small_list(&ctx, &mut program, view | LVS_NOSCROLL);
            for index in 0..30 {
                insert_item(&ctx, &mut program, plain, Some("item"), index, 0, 0);
            }
            assert_eq!((list_bars(&ctx, plain), client_size(&ctx, plain)), (0, (146, 96)));
        }
    }

    /// LVM_GETITEMRECT's `part` (LVIR_*) of item `index`.
    fn lv_rect(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, part: u32) -> (i32, i32, i32, i32) {
        program.write_u32(0x7_0000, part).unwrap();
        assert_eq!(listview_proc(ctx, program, list, 0x100E, index, 0x7_0000), 1, "item {index}");
        let mut at = |offset: u32| program.read_u32(0x7_0000 + offset).unwrap() as i32;
        (at(0), at(4), at(8), at(12))
    }

    /// A list view of a size, with WS_EX_CLIENTEDGE.
    fn sized_list(ctx: &ApiContext, program: &mut Program, style: u32, width: i32, height: i32) -> u32 {
        let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | style, ex_style: user::WS_EX_CLIENTEDGE, parent: PARENT, x: 10, y: 10, width, height, ..Default::default() };
        user::create_window(ctx, program, params)
    }

    /// LVM_GETITEMPOSITION, and what it answered.
    fn lv_position(ctx: &ApiContext, program: &mut Program, list: u32, index: u32) -> (u32, (i32, i32)) {
        let got = listview_proc(ctx, program, list, 0x1010, index, 0x7_0000);
        (got, (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32))
    }

    /// LVM_SETITEMPOSITION's answer.
    fn set_position(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, (x, y): (i32, i32)) -> u32 {
        listview_proc(ctx, program, list, 0x100F, index, (x as u16 as u32) | (y as u16 as u32) << 16)
    }

    /// LVM_GETORIGIN.
    fn lv_origin(ctx: &ApiContext, program: &mut Program, list: u32) -> (i32, i32) {
        assert_eq!(listview_proc(ctx, program, list, 0x1029, 0, 0x7_0000), 1);
        (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32)
    }

    /// #918 (Windows Server 2022 and 2025, windows-oracle run
    /// 50481418143 of scripts/windows-oracle/lvicon927.c, kept as
    /// testdata/lvicon927-windows.txt; the MIRROR guest's "a list view,
    /// LVS_LIST, six items, columns 70 wide", run 50472016596): a list
    /// view's items are their whole cells, a column by a row, with no
    /// image where there is no image list; its columns are 96 wide for
    /// narrow labels and as wide as LVM_SETCOLUMNWIDTH says (column 0,
    /// a width over 0; anything else answers 0 and changes nothing).
    /// 190 x 50 with six items, the horizontal bar takes the second
    /// row's room: one row of six columns. With LVS_NOSCROLL each
    /// column has one item (#927).
    #[test]
    fn a_list_views_columns_are_as_wide_as_lvm_setcolumnwidth_says() {
        const ORACLE: &str = include_str!("testdata/lvicon927-windows.txt");
        for line in [
            "  190 x 50, six items \"Item N\": style 5010000b, client 186 x 29; SB_HORZ 1: 0..5 page 1 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
            "  190 x 50, six items \"Item N\": count 6, per page 1, top index 0, column width 96,",
            "  190 x 50, six items \"Item N\": item 1: bounds 96 0 192 16 icon 96 0 96 16 label 96 0 192 16 select 96 0 192 16\n",
            "  LVM_SETCOLUMNWIDTH 0, 70 answers 1\n",
            "  columns 70: style 5010000b, client 186 x 29; SB_HORZ 1: 0..5 page 2 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
            "  columns 70: item 0: bounds 0 0 70 16 icon 0 0 0 16 label 0 0 70 16 select 0 0 70 16\n",
            "  columns 70: item 5: bounds 350 0 420 16 icon 350 0 350 16 label 350 0 420 16 select 350 0 420 16\n",
            "   WM_HSCROLL SB_LINERIGHT: origin 0: 0,0, top index 1, SB_HORZ pos 1, SB_VERT pos 0; item 0 bounds -70 0 0 16\n",
            "  columns 20: style 5000000b, client 186 x 46; SB_HORZ 1: 0..5 page 6 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
            "  columns 20: item 5: bounds 100 0 120 16 icon 100 0 100 16 label 100 0 120 16 select 100 0 120 16\n",
            "  LVM_SETCOLUMNWIDTH 0, LVSCW_AUTOSIZE answers 0\n",
            "  LVM_SETCOLUMNWIDTH 0, 0 answers 0\n",
            "  LVM_SETCOLUMNWIDTH 1, 50 answers 0\n",
            "  LVS_LIST | LVS_NOSCROLL 150 x 100, 30 items: style 50002003, client 146 x 96; SB_HORZ 0: 0..0 page 0 pos 0; SB_VERT 0: 0..0 page 0 pos 0\n",
            "  LVS_LIST | LVS_NOSCROLL 150 x 100, 30 items: item 1: bounds 96 0 192 16 icon 96 0 96 16 label 96 0 192 16 select 96 0 192 16\n",
            "  LVS_LIST | LVS_NOSCROLL 150 x 100, 30 items: item 29: bounds 2784 0 2880 16 icon 2784 0 2784 16 label 2784 0 2880 16 select 2784 0 2880 16\n",
            "  LVS_NOSCROLL, columns 40: item 29: bounds 1160 0 1200 16 icon 1160 0 1160 16 label 1160 0 1200 16 select 1160 0 1200 16\n",
            "  LVS_SMALLICON: LVM_SETCOLUMNWIDTH 0, 70 answers 0\n",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let (ctx, mut program, _) = program_list(4, LVS_LIST);
        let list = sized_list(&ctx, &mut program, LVS_LIST | 0x8, 190, 50);
        for index in 0..6 {
            insert_item(&ctx, &mut program, list, Some(&format!("Item {index}")), index, 0, 0);
        }
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 0)), (user::WS_HSCROLL, (186, 29), (0, 5, 0, 1)));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 96, "LVM_GETCOLUMNWIDTH");
        let all = |program: &mut Program, list: u32, index: u32| [0, 1, 2, 3].map(|part| lv_rect(&ctx, program, list, index, part));
        assert_eq!(all(&mut program, list, 0), [(0, 0, 96, 16), (0, 0, 0, 16), (0, 0, 96, 16), (0, 0, 96, 16)]);
        assert_eq!(all(&mut program, list, 1), [(96, 0, 192, 16), (96, 0, 96, 16), (96, 0, 192, 16), (96, 0, 192, 16)]);
        assert_eq!(lv_rect(&ctx, &mut program, list, 5, 0), (480, 0, 576, 16));
        // Columns of 70: one row of six, two of them on show.
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, 0, 70), 1, "LVM_SETCOLUMNWIDTH");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 70);
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 0)), (user::WS_HSCROLL, (186, 29), (0, 5, 0, 2)));
        for index in 0..6 {
            let left = 70 * index as i32;
            assert_eq!(all(&mut program, list, index), [(left, 0, left + 70, 16), (left, 0, left, 16), (left, 0, left + 70, 16), (left, 0, left + 70, 16)], "item {index}");
        }
        listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
        assert_eq!((list_bar(&ctx, list, 0).2, lv_rect(&ctx, &mut program, list, 0, 0), listview_proc(&ctx, &mut program, list, 0x1027, 0, 0)), (1, (-70, 0, 0, 16), 1), "SB_LINERIGHT");
        listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
        // Columns of 20: all six fit, in the one row above where the
        // bar would be.
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, 0, 20), 1);
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (186, 46)));
        assert_eq!(all(&mut program, list, 5), [(100, 0, 120, 16), (100, 0, 100, 16), (100, 0, 120, 16), (100, 0, 120, 16)]);
        // What is refused: LVSCW_AUTOSIZE, no width, another column.
        for (column, width) in [(0, 0xFFFF), (0, 0), (1, 50)] {
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, column, width), 0, "column {column}, width {width}");
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 20);
        // Set before the items: the same.
        let first = sized_list(&ctx, &mut program, LVS_LIST, 190, 50);
        assert_eq!(listview_proc(&ctx, &mut program, first, 0x101E, 0, 70), 1);
        for index in 0..6 {
            insert_item(&ctx, &mut program, first, Some(&format!("Item {index}")), index, 0, 0);
        }
        assert_eq!((lv_rect(&ctx, &mut program, first, 5, 0), list_bar(&ctx, first, 0)), ((350, 0, 420, 16), (0, 5, 0, 2)));
        // LVS_NOSCROLL: one item in each column, no bar.
        let plain = sized_list(&ctx, &mut program, LVS_LIST | LVS_NOSCROLL, 150, 100);
        for index in 0..30 {
            insert_item(&ctx, &mut program, plain, Some(&format!("item {index}")), index, 0, 0);
        }
        assert_eq!((list_bars(&ctx, plain), client_size(&ctx, plain)), (0, (146, 96)));
        assert_eq!((lv_rect(&ctx, &mut program, plain, 1, 0), lv_rect(&ctx, &mut program, plain, 29, 0)), ((96, 0, 192, 16), (2784, 0, 2880, 16)));
        assert_eq!(listview_proc(&ctx, &mut program, plain, 0x101E, 0, 40), 1);
        assert_eq!(lv_rect(&ctx, &mut program, plain, 29, 0), (1160, 0, 1200, 16));
        // Small icons have no column to set.
        let small = sized_list(&ctx, &mut program, LVS_SMALLICON, 190, 50);
        insert_item(&ctx, &mut program, small, Some("Item 0"), 0, 0, 0);
        assert_eq!((listview_proc(&ctx, &mut program, small, 0x101E, 0, 70), listview_proc(&ctx, &mut program, small, 0x101D, 0, 0)), (0, 0));
    }

    /// An image list of `size` by `size` (no images in it).
    fn image_list_of(ctx: &ApiContext, handle: u32, size: i32) -> u32 {
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(handle, crate::win32::commctrl::ImageList { width: size, height: size, ..Default::default() });
        handle
    }

    /// #918 (the same runs; the MIRROR guest's "a list view, LVS_ICON,
    /// icon spacing 60 x 40, four items"): large icons are their image
    /// list's images and 43 apart (43 with no image list, 75 with images
    /// of 32), or as far as LVM_SETICONSPACING says, which answers the
    /// spacing before. An item's icon rectangle is the image and 8
    /// either side, 2 above and below, in the middle of its cell's top;
    /// its label its text and 4, 2 under that, a row and a pixel high,
    /// in the middle too. 190 x 50 with a spacing of 60 x 40, four items
    /// "It N" (20 wide on Windows) are at 20,0..40,23, 80,0..100,23,
    /// 140,0..160,23 and 20,40..40,63: three to a row, of the client
    /// area without its vertical bar. A line of either bar is half the
    /// spacing (#927).
    #[test]
    fn large_icons_are_as_far_apart_as_their_images_or_lvm_seticonspacing_say() {
        const ORACLE: &str = include_str!("testdata/lvicon927-windows.txt");
        for line in [
            "  LVM_SETICONSPACING 60 x 40 answers 43 x 43\n",
            "  four items: style 50200108, client 169 x 46; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..64 page 46 pos 0\n",
            "  four items: count 4, per page 4, top index 0, column width 0, spacing 60 x 40 (small 96 x 16),",
            "  four items: item 0: bounds 20 0 40 23 icon 22 0 38 4 label 20 6 40 23 select 20 0 40 23\n",
            "  four items: item 1: bounds 80 0 100 23 icon 82 0 98 4 label 80 6 100 23 select 80 0 100 23\n",
            "  four items: item 2: bounds 140 0 160 23 icon 142 0 158 4 label 140 6 160 23 select 140 0 160 23\n",
            "  four items: item 3: bounds 20 40 40 63 icon 22 40 38 44 label 20 46 40 63 select 20 40 40 63\n",
            "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,19, top index 0, SB_HORZ pos 0, SB_VERT pos 19; item 0 bounds 20 -19 40 4\n",
            "  empty: count 0, per page 0, top index 0, column width 0, spacing 43 x 43 (small 96 x 16),",
            "  empty: count 0, per page 0, top index 0, column width 0, spacing 59 x 59 (small 96 x 16),",
            "  empty: count 0, per page 0, top index 0, column width 0, spacing 75 x 75 (small 96 x 16),",
            "  empty: count 0, per page 0, top index 0, column width 0, spacing 91 x 91 (small 96 x 16),",
            "  12 items: item 0: bounds 3 0 40 23 icon 13 0 29 4 label 3 6 40 23 select 3 0 40 23\n",
            "  12 items: item 0: bounds 11 0 48 39 icon 13 0 45 20 label 11 22 48 39 select 11 0 48 39\n",
            "  12 items: item 0: bounds 13 0 61 55 icon 13 0 61 36 label 19 38 56 55 select 13 0 61 55\n",
            "  12 items: item 0: bounds 13 0 77 71 icon 13 0 77 52 label 27 54 64 71 select 13 0 77 71\n",
            "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,21, top index 0, SB_HORZ pos 0, SB_VERT pos 21; item 0 bounds 3 -21 40 2\n",
            "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,29, top index 0, SB_HORZ pos 0, SB_VERT pos 29; item 0 bounds 11 -29 48 10\n",
            "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,37, top index 0, SB_HORZ pos 0, SB_VERT pos 37; item 0 bounds 13 -37 61 18\n",
            "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,45, top index 0, SB_HORZ pos 0, SB_VERT pos 45; item 0 bounds 13 -45 77 26\n",
            "  LVM_SETICONSPACING 60 x 40 answers 75 x 75\n",
            "  LVM_SETICONSPACING 0 x 0 answers 1 x 1\n  after 0 x 0: style 50300000, client 169 x 79; SB_HORZ 1: 0..173 page 169 pos 0; SB_VERT 1: 0..110 page 79 pos 0\n  after 0 x 0: count 12, per page 12, top index 0, column width 0, spacing 1 x 1 ",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let (ctx, mut program, _) = program_list(4, 0);
        let pair = |x: i32, y: i32| (x as u32) | (y as u32) << 16;
        // The label of `text` in a cell at (x, y) `spacing` wide, under
        // an icon rectangle `icon` high.
        let label_of = |list: u32, text: &str, (x, y): (i32, i32), spacing: i32, icon: i32| {
            let width = ListFont::of(&ctx, list).line_width(&units(text)) + 4;
            assert!(width < spacing, "{text:?} is {width} wide");
            // (In the middle of the image: Windows' "item 10", 43 wide,
            // is at 9 of a spacing of 60, lv977.c.)
            let left = x + spacing / 2 - width / 2;
            (left, y + icon + 2, left + width, y + icon + 2 + 17)
        };
        let list = sized_list(&ctx, &mut program, LVS_ICON | LVS_AUTOARRANGE | 0x8, 190, 50);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(43, 43), "LVM_GETITEMSPACING");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, pair(60, 40)), pair(43, 43), "LVM_SETICONSPACING");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(60, 40));
        for index in 0..4 {
            insert_item(&ctx, &mut program, list, Some(&format!("It {index}")), index, 0, 0);
        }
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 1), list_bar(&ctx, list, 0)), (user::WS_VSCROLL, (169, 46), (0, 64, 0, 46), (0, 100, 0, 0)));
        for (index, (x, y)) in [(0, 0), (60, 0), (120, 0), (0, 40)].into_iter().enumerate() {
            let label = label_of(list, &format!("It {index}"), (x, y), 60, 4);
            let icon = (x + 22, y, x + 38, y + 4);
            let bounds = (icon.0.min(label.0), y, icon.2.max(label.2), y + 23);
            assert_eq!([0, 1, 2, 3].map(|part| lv_rect(&ctx, &mut program, list, index as u32, part)), [bounds, icon, label, bounds], "item {index}");
        }
        listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
        assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (19, (0, 19)), "a line of 20, to the end");
        // 0 x 0 changes nothing; -1 is the image list's spacing again,
        // which LVM_GETITEMSPACING answers as 65535 (#977).
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, 0), pair(60, 40));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, pair(-1, -1) | 0xFFFF), pair(60, 40));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), 0xFFFF_FFFF);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, pair(60, -1) | 0xFFFF_0000), 0xFFFF_FFFF);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(60, 0xFFFF));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, 0xFFFF_FFFF), pair(60, 0xFFFF));
        // By the image list: the spacing, an item's parts, a line.
        for (n, (size, spacing, icon)) in [(0, 43, (13, 0, 29, 4)), (16, 59, (13, 0, 45, 20)), (32, 75, (13, 0, 61, 36)), (48, 91, (13, 0, 77, 52))].into_iter().enumerate() {
            let list = sized_list(&ctx, &mut program, LVS_ICON, 150, 100);
            if size != 0 {
                let images = image_list_of(&ctx, 0x00A1_0010 + n as u32, size);
                listview_proc(&ctx, &mut program, list, 0x1003, 0, images);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(spacing, spacing), "images of {size}");
            for index in 0..12 {
                insert_item(&ctx, &mut program, list, Some("item"), index, 0, 0);
            }
            let label = label_of(list, "item", (0, 0), spacing, icon.3);
            let bounds = (icon.0.min(label.0), 0, icon.2.max(label.2), label.3);
            assert_eq!([0, 1, 2, 3].map(|part| lv_rect(&ctx, &mut program, list, 0, part)), [bounds, icon, label, bounds], "images of {size}");
            assert_eq!(label.3, size + 4 + 2 + 17);
            let across = 146 / spacing;
            assert_eq!(lv_rect(&ctx, &mut program, list, across as u32, 1), (icon.0, spacing, icon.2, spacing + icon.3), "images of {size}: {across} to a row");
            listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
            assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (spacing / 2, (0, spacing / 2)), "images of {size}: SB_LINEDOWN");
        }
        // LVM_SETICONSPACING with an image list answers its spacing.
        let list = sized_list(&ctx, &mut program, LVS_ICON, 190, 100);
        listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A1_0020, 32));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, pair(60, 40)), pair(75, 75));
    }

    /// #977 (Windows Server 2025, windows-oracle run 50496805347 of
    /// scripts/windows-oracle/lv977.c, kept as testdata/lv977-windows.txt):
    /// items added take their places when the list is next asked where
    /// they are, in the room the view had when the first of them came,
    /// each in the first free cell from the one after the last taken.
    /// Twelve in a view 190 x 100 (four cells of 43 to a row, three
    /// beside the vertical bar): added all at once, or with
    /// LVM_GETITEMCOUNT between, four to a row; asked for each one's
    /// rectangle as it comes, the ninth on (in the third row, under the
    /// bar) three to a row, from the cell after the last.
    #[test]
    fn icons_added_take_their_places_when_asked_where_they_are() {
        const ORACLE: &str = include_str!("testdata/lv977-windows.txt");
        for line in [
            "  all, then spin: item 3: position 1: 150,2;",
            "  all, then spin: item 7: position 1: 150,45;",
            "  all, then spin: item 11: position 1: 150,88;",
            "  one at a time, LVM_GETITEMRECT of each: item 7: position 1: 150,45;",
            "  one at a time, LVM_GETITEMRECT of each: item 11: position 1: 107,131;",
            "  one at a time, spin after each: item 11: position 1: 107,131;",
            "  one at a time, LVM_GETITEMCOUNT after each: item 11: position 1: 150,88;",
            "  one at a time, LVM_GETVIEWRECT after each: item 11: position 1: 150,88;",
            "  one at a time, LVM_GETORIGIN after each: item 11: position 1: 150,88;",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let (ctx, mut program, _) = program_list(4, 0);
        for asked in [None, Some(0x100E), Some(0x1004), Some(0x1029)] {
            let list = sized_list(&ctx, &mut program, LVS_ICON, 190, 100);
            for index in 0..12 {
                insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
                if let Some(msg) = asked {
                    program.write_u32(0x7_0000, 0).unwrap();
                    listview_proc(&ctx, &mut program, list, msg, index, 0x7_0000);
                }
            }
            let rows = if asked == Some(0x100E) { [(150, 2), (150, 45), (107, 131)] } else { [(150, 2), (150, 45), (150, 88)] };
            assert_eq!([3, 7, 11].map(|index| lv_position(&ctx, &mut program, list, index)), rows.map(|point| (1, point)), "asked {asked:?}");
            // An image's corner, in the middle of its cell, 2 down.
            assert_eq!(lv_rect(&ctx, &mut program, list, 11, 1).1, rows[2].1 - 2);
        }
    }

    /// #977 (the same run): LVM_GETITEMPOSITION is a large icon's
    /// image's corner, in the middle of its cell 2 under its top; a small
    /// icon's and a list-mode item's cell's corner; a report row's
    /// image's, 2 in. Four items in a view 150 x 100, with no image list
    /// and with images of 16 and 32.
    #[test]
    fn lvm_getitemposition_is_an_items_point_in_each_view() {
        const ORACLE: &str = include_str!("testdata/lv977-windows.txt");
        let cases: [(u32, i32, [(i32, i32); 2]); 9] = [
            (LVS_ICON, 0, [(64, 2), (21, 45)]),
            (LVS_ICON, 16, [(80, 2), (80, 61)]),
            (LVS_ICON, 32, [(21, 77), (21, 227)]),
            (LVS_SMALLICON, 0, [(0, 16), (0, 48)]),
            (LVS_SMALLICON, 16, [(0, 17), (0, 51)]),
            (LVS_SMALLICON, 32, [(0, 33), (0, 99)]),
            (LVS_LIST, 32, [(0, 33), (128, 33)]),
            (LVS_REPORT, 0, [(2, 16), (2, 48)]),
            (LVS_REPORT, 16, [(2, 17), (2, 51)]),
        ];
        let names = |view: u32| ["LVS_ICON", "LVS_REPORT", "LVS_SMALLICON", "LVS_LIST"][view as usize];
        for (view, size, [one, three]) in cases {
            for (index, (x, y)) in [(1, one), (3, three)] {
                let line = format!("  {}, images {size}: item {index}: position 1: {x},{y};", names(view));
                assert!(ORACLE.contains(&line), "{line}");
            }
        }
        let (ctx, mut program, _) = program_list(4, 0);
        for (view, size, [one, three]) in cases {
            let list = sized_list(&ctx, &mut program, view | LVS_NOCOLUMNHEADER, 150, 100);
            if size > 0 {
                let images = image_list_of(&ctx, 0x00A9_0000 + size as u32, size);
                listview_proc(&ctx, &mut program, list, 0x1003, 0, images);
                listview_proc(&ctx, &mut program, list, 0x1003, 1, images);
            }
            if view == LVS_REPORT {
                fill(&ctx, &mut program, list, &[("", 80)], &[]);
            }
            for index in 0..4 {
                insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
            }
            assert_eq!([1, 3].map(|index| lv_position(&ctx, &mut program, list, index)), [(1, one), (1, three)], "view {view}, images {size}");
            assert_eq!(lv_position(&ctx, &mut program, list, 4).0, 0, "no such item");
        }
    }

    /// #1058 (Windows, lv1058.c, run 50529942212): WinForms' ListView in
    /// View.SmallIcon (LVS_SMALLICON | LVS_AUTOARRANGE |
    /// LVS_SHAREIMAGELISTS, a 3D border) with a 16 x 16 ImageList and
    /// three items lays them in cells of 112, one to a row until two fit
    /// across: down in 140 x 80 and 200 x 80, two to a row from 230, three
    /// in 360. Version 5's rows are 17 apart; version 6's are 19 in Segoe
    /// UI 9, the text and 4 (#1066; OTW's Selawik makes 20).
    #[test]
    fn a_winforms_small_icon_list_lays_its_items_out_as_windows_does() {
        const V5: &str = include_str!("testdata/lv1058-windows.txt");
        const V6: &str = include_str!("testdata/lv1058v6-windows.txt");
        // "item i at x,y" of a line of the run.
        let places = |oracle: &str, prefix: &str| -> Vec<(i32, i32)> {
            let line = oracle.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"));
            line.split("; item ")
                .skip(1)
                .map(|item| {
                    let at = item.split(" at ").nth(1).unwrap().split(' ').next().unwrap();
                    let (x, y) = at.split_once(',').unwrap();
                    (x.parse().unwrap(), y.parse().unwrap())
                })
                .collect()
        };
        let (ctx, mut program, _) = program_list(4, 0);
        let images = image_list_of(&ctx, 0x00AA_1058, 16);
        for width in [140, 200, 230, 240, 260, 300, 360] {
            let list = sized_list(&ctx, &mut program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, width, 80);
            listview_proc(&ctx, &mut program, list, 0x1003, 1, images);
            for (index, label) in ["One", "Two", "Three"].into_iter().enumerate() {
                insert_item(&ctx, &mut program, list, Some(label), index as u32, 0, 0);
            }
            let got: Vec<(i32, i32)> = (0..3).map(|index| lv_position(&ctx, &mut program, list, index).1).collect();
            assert_eq!(got, places(V5, &format!("system font, {width} x 80, 3 items:")), "version 5, {width} wide");
        }
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let segoe = font_handle(&ctx, "Segoe UI", -12);
        for width in [140, 200, 230, 240, 260, 300, 360] {
            let list = sized_list(&ctx, &mut program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, width, 80);
            listview_proc(&ctx, &mut program, list, user::WM_SETFONT, segoe, 1);
            listview_proc(&ctx, &mut program, list, 0x1003, 1, images);
            for (index, label) in ["One", "Two", "Three"].into_iter().enumerate() {
                insert_item(&ctx, &mut program, list, Some(label), index as u32, 0, 0);
            }
            let got: Vec<(i32, i32)> = (0..3).map(|index| lv_position(&ctx, &mut program, list, index).1).collect();
            // (Rows of the text and 4: Segoe UI 9's cell is 15 there,
            // Selawik's 16 here.)
            let pitch = small_icon_rows_v6(ListFont::of(&ctx, list).text_height(), 16, false).1;
            let want: Vec<(i32, i32)> = places(V6, &format!("Segoe UI 9, {width} x 80, 3 items:")).into_iter().map(|(x, y)| (x, y / 19 * pitch)).collect();
            assert_eq!(got, want, "version 6, {width} wide");
        }
    }

    /// #1066: version 6's small icons, replayed from Windows Server 2025
    /// (`scripts/windows-oracle/lv1066.c`, runs 50547136013 and
    /// 50548981909, kept as `testdata/lv1066v6-windows.txt`; Server 2022
    /// the same but for text widths). The rows' rule
    /// (`small_icon_rows_v6`) against round 2's fonts of 12 to 32 and
    /// images of 0 to 48. Then, with the system font and Segoe UI 9, with
    /// and without the Explorer theme, with no images and images of 16
    /// and 32: LVM_GETITEMSPACING, each item's LVM_GETITEMPOSITION and its
    /// rectangles' edges (a label is its text and 4); what LVM_HITTEST
    /// finds left of the labels' ends; a list too low for its items (its
    /// SB_VERT range, LVM_GETORIGIN, LVM_SCROLL, LVM_ENSUREVISIBLE);
    /// LVM_SETITEMPOSITION. Those fonts' cells are 15 high there and not
    /// here (OTW's face 14, Selawik for Segoe UI 16), so the rows are
    /// taken as the rule makes them from each font's cell: where Windows'
    /// item is k rows of its pitch down, ours is k rows of ours, its
    /// bounds 2 under that and as high as the rule says. The Explorer
    /// theme without images in the list's own font has the rows measured
    /// before the theme (#1087, `small_icon_rows_now`: rows of 19 and
    /// bounds 18 high, where WM_SETFONT of the same Segoe UI 9 makes 20
    /// and 19). Left out: SB_LINEDOWN's 21 pixels.
    #[test]
    fn version_6s_small_icons_sit_2_down_in_rows_of_the_text_and_4_as_on_windows() {
        const ORACLE: &str = include_str!("testdata/lv1066v6-windows.txt");
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
        // The rule, against every case of round 2.
        let mut rules = 0;
        for line in ORACLE.lines().skip_while(|l| *l != "1066 round 2").skip(1).take_while(|l| l.starts_with("  ")) {
            let (case, rest) = line.trim().split_once(": tmHeight ").unwrap();
            let image = numbers(case.rsplit_once("images ").unwrap().1)[0];
            let explorer = case.contains("Explorer");
            // (The rows measured with the theme: the list was given it,
            // then a font or images; in its own font without images,
            // measured as made, before it.)
            let measured = explorer && !(case.starts_with("default") && image == 0);
            let n = numbers(rest);
            let (text, pitch, bounds) = (n[0], n[1], n[3] - n[2]);
            assert_eq!(n[2], 2, "{line}");
            assert_eq!(small_icon_rows_now(text, image, measured, explorer), (bounds, pitch), "{line}");
            rules += 1;
        }
        assert_eq!(rules, 8 * 18);
        let (ctx, mut program, _) = program_list(4, 0);
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let segoe = font_handle(&ctx, "Segoe UI", -12);
        let images = [0, image_list_of(&ctx, 0x00AA_1066, 16), image_list_of(&ctx, 0x00AA_1067, 32)];
        let names = ["One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight"];
        let make = |ctx: &ApiContext, program: &mut Program, style: u32, (w, h): (i32, i32), segoe_font: bool, explorer: bool, count: usize, list: u32| {
            let lv = sized_list(ctx, program, style | 0x40, w, h);
            if explorer {
                ctx.shared.borrow_mut().uxtheme.window_names.insert(lv, (Some("Explorer".into()), None));
            }
            if segoe_font {
                listview_proc(ctx, program, lv, user::WM_SETFONT, segoe, 1);
            }
            if list != 0 {
                listview_proc(ctx, program, lv, 0x1003, 1, list);
                listview_proc(ctx, program, lv, 0x1003, 0, list);
            }
            for (index, label) in names.iter().take(count).enumerate() {
                insert_item(ctx, program, lv, Some(label), index as u32, 0, 0);
            }
            lv
        };
        // Windows' rows and bounds (pitch, height) and ours.
        type Rows = ((i32, i32), (i32, i32));
        let rows_of = |ctx: &ApiContext, lv: u32, image: i32, measured: bool, explorer: bool| -> Rows {
            let (bounds, pitch) = small_icon_rows_now(15, image, measured, explorer);
            let (ours_bounds, ours_pitch) = small_icon_rows_now(ListFont::of(ctx, lv).text_height(), image, measured, explorer);
            ((pitch, bounds), (ours_pitch, ours_bounds))
        };
        // A y of Windows' k rows (and 0 or 2 more) down, ours.
        let down = |y: i32, ((pitch, _), (ours, _)): Rows| y.div_euclid(pitch) * ours + y.rem_euclid(pitch);
        // Each item line against ours.
        let compare = |ctx: &ApiContext, program: &mut Program, lv: u32, case: &str, line: &str, rows: Rows| {
            let (head, rects) = line.trim().split_once(": ").unwrap();
            let n = numbers(head);
            let index = n[0] as u32;
            let (got, point) = lv_position(ctx, program, lv, index);
            assert_eq!((got, point), (1, (n[1], down(n[2], rows))), "{case}: item {index}");
            let want = numbers(rects);
            let width = ListFont::of(ctx, lv).line_width(&names[index as usize].encode_utf16().collect::<Vec<u16>>());
            let label = lv_rect(ctx, program, lv, index, LVIR_LABEL);
            assert_eq!(label.2 - label.0, width + 4, "{case}: item {index} label");
            for (k, part) in [LVIR_BOUNDS, LVIR_ICON, LVIR_LABEL, LVIR_SELECTBOUNDS].into_iter().enumerate() {
                let w = &want[4 * k..4 * k + 4];
                assert_eq!((w[1] - n[2], w[3] - w[1]), (2, rows.0 .1), "{case}: item {index} part {part}: Windows' by the rule");
                let ours = lv_rect(ctx, program, lv, index, part);
                let right = if part == LVIR_ICON { w[2] } else { label.2 };
                assert_eq!(ours, (w[0], point.1 + 2, right, point.1 + 2 + rows.1 .1), "{case}: item {index} part {part}");
            }
        };
        let mut checked = 0;
        let lines: Vec<&str> = ORACLE.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            let Some(case) = line.strip_prefix("1066 ").filter(|c| c.contains("items: client")) else { continue };
            let (name, rest) = case.split_once(": client").unwrap();
            if name.starts_with("LVS_") || name.starts_with("no LVS_AUTOARRANGE") {
                continue;
            }
            let explorer = name.contains("Explorer");
            let segoe_font = name.starts_with("Segoe");
            let image = numbers(name.split_once("images ").unwrap().1)[0];
            let size = numbers(name.split_once(", images").unwrap().1);
            let (w, h, count) = (size[1], size[2], size[3] as usize);
            let lv = make(&ctx, &mut program, LVS_SMALLICON | LVS_AUTOARRANGE, (w, h), segoe_font, explorer, count, images[[0, 16, 32].iter().position(|&s| s == image).unwrap()]);
            // (Measured with the theme when a font or images came after it.)
            let rows = rows_of(&ctx, lv, image, explorer && (segoe_font || image != 0), explorer);
            let spacing = numbers(rest.split_once("small spacing ").unwrap().1);
            assert_eq!(spacing[1], rows.0 .0, "{name}: Windows' rows by the rule");
            let ours = listview_proc(&ctx, &mut program, lv, 0x1033, 1, 0);
            assert_eq!((ours & 0xFFFF, ours >> 16), (spacing[0] as u32, rows.1 .0 as u32), "{name}: LVM_GETITEMSPACING");
            let mut next = at + 1;
            while let Some(item) = lines.get(next).filter(|l| l.starts_with("  item ")) {
                compare(&ctx, &mut program, lv, name, item, rows);
                checked += 1;
                next += 1;
            }
            // What LVM_HITTEST finds, left of where the labels end: down
            // a column the rows' edges, across one the parts.
            while let Some(hits) = lines.get(next).and_then(|l| l.strip_prefix("  hits at ")) {
                next += 1;
                let (axis, rest) = hits.split_once(": ").unwrap();
                let fixed = numbers(axis)[0];
                let column = axis.starts_with('x');
                if column && fixed > 40 {
                    continue;
                }
                let mut ours = Vec::new();
                let mut last = None;
                for along in 0..=if column { 50 } else { 40 } {
                    let (x, y) = if column { (fixed, along) } else { (along, fixed) };
                    for (offset, value) in [(0, x as u32), (4, y as u32), (8, 0), (12, 0)] {
                        program.write_u32(0x7_1000 + offset, value).unwrap();
                    }
                    let item = listview_proc(&ctx, &mut program, lv, 0x1012, 0, 0x7_1000) as i32;
                    let flags = program.read_u32(0x7_1008).unwrap();
                    if last != Some((item, flags)) {
                        ours.push(format!("{along}:{item}/{flags:x}"));
                    }
                    last = Some((item, flags));
                }
                let want: Vec<String> = rest
                    .split(' ')
                    .filter_map(|p| {
                        let (at, what) = p.split_once(':').unwrap();
                        let at: i32 = at.parse().unwrap();
                        match column {
                            true => Some(format!("{}:{what}", if at < 2 { at } else { 2 + down(at - 2, rows) })),
                            false => (at <= 40).then(|| p.to_string()),
                        }
                    })
                    .collect();
                assert_eq!(ours, want, "{name}: hits at {axis}");
                checked += 1;
            }
            // A list too low for its items: the view 4 past the last
            // item's bounds; LVM_GETORIGIN 2 above the bar's position.
            if count == 8 {
                let bars = |at: usize| numbers(lines[at].split_once("SB_VERT ").unwrap().1);
                let (made, ensured) = (bars(next), bars(next + 3));
                let last = |(pitch, bounds): (i32, i32)| 7 * pitch + 2 + bounds;
                assert_eq!((made[1], ensured[3]), (last(rows.0) + 3, last(rows.0) - 66), "{name}: Windows' by the rule");
                assert_eq!(list_bar(&ctx, lv, 1), (0, last(rows.1) + 3, 0, 66), "{name}: SB_VERT");
                assert_eq!(lv_origin(&ctx, &mut program, lv), (0, -2), "{name}: LVM_GETORIGIN as made");
                listview_proc(&ctx, &mut program, lv, 0x1014, 0, 30);
                assert_eq!((list_bar(&ctx, lv, 1).2, lv_origin(&ctx, &mut program, lv)), (30, (0, 28)), "{name}: LVM_SCROLL 0,30");
                listview_proc(&ctx, &mut program, lv, 0x1013, 7, 0);
                let pos = last(rows.1) - 66;
                assert_eq!((list_bar(&ctx, lv, 1).2, lv_origin(&ctx, &mut program, lv)), (pos, (0, pos - 2)), "{name}: LVM_ENSUREVISIBLE 7");
                checked += 1;
            }
        }
        // LVM_SETITEMPOSITION: the bounds 2 under the point too.
        let lv = make(&ctx, &mut program, LVS_SMALLICON, (300, 120), true, false, 6, images[1]);
        assert_eq!(set_position(&ctx, &mut program, lv, 1, (40, 50)), 1);
        let rows = rows_of(&ctx, lv, 16, false, false);
        let moved = lines.iter().skip_while(|l| !l.starts_with("1066 then item 1 put at 40,50")).nth(2).unwrap();
        assert!(moved.starts_with("  item 1 at 40,50: bounds 40 52 82 71 icon 40 52 56 71"), "{moved}");
        assert_eq!(lv_position(&ctx, &mut program, lv, 1), (1, (40, 50)));
        assert_eq!(lv_rect(&ctx, &mut program, lv, 1, LVIR_ICON), (40, 52, 56, 52 + rows.1 .1));
        assert!(checked >= 12 * 4 + 8 + 2 + 7 + 2, "{checked}");
    }

    /// #1087: version 6's small icons' rows are measured when the list is
    /// made, at WM_SETFONT and at a few other changes, with the theme the
    /// list has then, and their bounds follow the theme at once
    /// (`small_icon_rows_now`, `measure_small_rows`). Replayed from Windows
    /// Server 2025 (`scripts/windows-oracle/lv1066.c` rounds lv1087,
    /// lv1087b and lv1087c, run 50596666966, kept as
    /// `testdata/lv1087v6-windows.txt`; Server 2022 the same but for text
    /// widths): small-icon lists with no images and images of 16, with
    /// and without the Explorer theme, after each of a run of WM_SETFONTs
    /// (the list's own font, the icon title font Segoe UI 9, and fonts with
    /// cells of 13 to 23); lists whose theme came after their rows were
    /// measured, before and after each of 34 messages. Windows' rows'
    /// pitch (LVM_GETITEMSPACING) and item 0's bounds' height say whether
    /// the list has the theme (the bounds a pixel less than the rows) and
    /// whether the rows were measured with it; ours, after the same steps,
    /// are the rule's for the same with our font's cell (Segoe UI 9's is 15
    /// there and Selawik's 16 here, #1083; the list's own font 15 there,
    /// OTW's face 14 here). Left out: WM_SETFONT of the handle WM_GETFONT
    /// gave for the list's own font, which the list deletes as it takes
    /// another (the system font's metrics then).
    #[test]
    fn small_icon_rows_are_measured_again_where_windows_measures_them() {
        use crate::win32::nt6::testing::wide;
        const ORACLE: &str = include_str!("testdata/lv1087v6-windows.txt");
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
        // A state line's rows' pitch and item 0's bounds' height.
        let windows = |line: &str| -> (i32, i32) {
            let spacing = numbers(line.split_once("spacing ").unwrap().1);
            let bounds = numbers(line.split_once("bounds ").unwrap().1);
            (spacing[1], bounds[3] - bounds[1])
        };
        let (ctx, mut program, _) = program_list(4, 0);
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let segoe = font_handle(&ctx, "Segoe UI", -12);
        let (same, other, big) = (image_list_of(&ctx, 0x00AA_1087, 16), image_list_of(&ctx, 0x00AA_1088, 16), image_list_of(&ctx, 0x00AA_1089, 32));
        let theme = |ctx: &ApiContext, program: &mut Program, lv: u32, explorer: bool| {
            let app = explorer.then(|| "Explorer".to_string());
            assert_eq!(crate::win32::uxtheme::set_window_theme(ctx, program, lv, app, None), 0);
        };
        // lv1066.c's make: the theme, then the images, then four items.
        let make = |ctx: &ApiContext, program: &mut Program, explorer: bool, images: bool| {
            let lv = sized_list(ctx, program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, 300, 200);
            if explorer {
                theme(ctx, program, lv, true);
            }
            if images {
                listview_proc(ctx, program, lv, 0x1003, 1, same);
                listview_proc(ctx, program, lv, 0x1003, 0, same);
            }
            for (index, label) in ["One", "Two", "Three", "Four"].into_iter().enumerate() {
                insert_item(ctx, program, lv, Some(label), index as u32, 0, 0);
            }
            lv
        };
        let style = |ctx: &ApiContext, program: &mut Program, lv: u32, view: u32| {
            let old = ctx.shared.borrow().gui.window(lv).unwrap().style;
            user::set_style(ctx, program, lv, -16, (old & !3) | view);
        };
        // One of lv1066.c's actions.
        let act = |ctx: &ApiContext, program: &mut Program, lv: u32, action: &str, explorer: bool| {
            let mut lv_send = |msg: u32, wparam: u32, lparam: u32| {
                send(ctx, program, lv, msg, wparam, lparam);
            };
            match action {
                "nothing" => {}
                "WM_SETFONT 0" => lv_send(user::WM_SETFONT, 0, 1),
                "WM_SETFONT Segoe UI -12" => lv_send(user::WM_SETFONT, segoe, 1),
                "LVM_SETIMAGELIST small the same" => lv_send(0x1003, 1, same),
                "LVM_SETIMAGELIST small another of 16" => lv_send(0x1003, 1, other),
                "LVM_SETIMAGELIST small 0" => lv_send(0x1003, 1, 0),
                "LVM_SETIMAGELIST small of 32" => lv_send(0x1003, 1, big),
                "LVM_SETIMAGELIST normal" => lv_send(0x1003, 0, other),
                "LVM_SETIMAGELIST state" => lv_send(0x1003, 2, other),
                "LVM_SETIMAGELIST state 0" => lv_send(0x1003, 2, 0),
                "LVM_SETVIEW list and back" => {
                    lv_send(0x108E, LVS_LIST, 0);
                    lv_send(0x108E, LVS_SMALLICON, 0);
                }
                "LVM_SETVIEW list" => lv_send(0x108E, LVS_LIST, 0),
                "LVM_SETVIEW small icon" => lv_send(0x108E, LVS_SMALLICON, 0),
                "LVS_EX_CHECKBOXES" => lv_send(0x1036, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES),
                "LVS_EX_CHECKBOXES off" => lv_send(0x1036, LVS_EX_CHECKBOXES, 0),
                "LVS_EX_FULLROWSELECT" => lv_send(0x1036, 0x20, 0x20),
                "LVS_EX_DOUBLEBUFFER" => lv_send(0x1036, 0x1_0000, 0x1_0000),
                "WM_THEMECHANGED" => lv_send(0x031A, 0, 0),
                "WM_SETTINGCHANGE" => lv_send(0x001A, 0, 0),
                "WM_SETTINGCHANGE SPI_SETICONTITLELOGFONT" => lv_send(0x001A, 0x22, 0),
                "WM_SETTINGCHANGE SPI_SETDESKWALLPAPER" => lv_send(0x001A, 0x14, 0),
                "WM_SETTINGCHANGE ImmersiveColorSet" => {
                    program.write_bytes(0x7_2200, &wide("ImmersiveColorSet")).unwrap();
                    send(ctx, program, lv, 0x001A, 0, 0x7_2200);
                }
                "WM_SYSCOLORCHANGE" => lv_send(0x0015, 0, 0),
                "RedrawWindow" => lv_send(0x000F, 0, 0),
                "WM_SETREDRAW" => {
                    lv_send(0x000B, 0, 0);
                    lv_send(0x000B, 1, 0);
                }
                "LVM_ARRANGE" => lv_send(0x1016, 0, 0),
                "LVM_SETICONSPACING 80 x 80" => lv_send(0x1035, 0, 80 | 80 << 16),
                "SetWindowPos 280 x 180" => {
                    user::set_window_pos(ctx, program, lv, 0, 0, 0, 280, 180, 0x16);
                }
                "LVM_INSERTITEM" => {
                    insert_item(ctx, program, lv, Some("More"), 9, 0, 0);
                }
                "LVM_SETITEMTEXT" => {
                    program.write_bytes(0x7_2100, &wide("Changed")).unwrap();
                    for (offset, value) in [(0, 0), (4, 0), (8, 0), (12, 0), (16, 0), (20, 0x7_2100), (24, 0)] {
                        program.write_u32(0x7_2000 + offset, value).unwrap();
                    }
                    send(ctx, program, lv, 0x1074, 0, 0x7_2000);
                }
                "SetWindowTheme the same again" => theme(ctx, program, lv, explorer),
                "style LVS_LIST and back" => {
                    style(ctx, program, lv, LVS_LIST);
                    style(ctx, program, lv, LVS_SMALLICON);
                }
                "style LVS_LIST" => style(ctx, program, lv, LVS_LIST),
                "style LVS_SMALLICON" | "style the same" => style(ctx, program, lv, LVS_SMALLICON),
                _ => panic!("{action}"),
            }
        };
        // Windows' line for a list with (`explorer`) or without the theme
        // and font cells of `cell` there, against ours: the rows measured
        // with the theme or without it (whichever gives Windows' pitch),
        // and the bounds as the theme is now.
        let mut checked = 0;
        let mut compare = |ctx: &ApiContext, program: &mut Program, lv: u32, line: &str, cell: i32, explorer: bool| {
            let (pitch, bounds) = windows(line);
            let image = with_list(ctx, lv, |list| list.small_rows.1);
            assert_eq!(pitch - bounds, i32::from(explorer), "{line}: Windows' bounds by the theme now");
            let measured: Vec<bool> = [false, true].into_iter().filter(|&m| small_icon_rows_now(cell, image, m, explorer) == (bounds, pitch)).collect();
            assert!(!measured.is_empty(), "{line}: Windows' rows by the rule");
            let ours_cell = ListFont::of(ctx, lv).text_height();
            let spacing = listview_proc(ctx, program, lv, 0x1033, 1, 0) >> 16;
            let rect = lv_rect(ctx, program, lv, 0, LVIR_BOUNDS);
            let ours = (rect.3 - rect.1, spacing as i32);
            let want: Vec<(i32, i32)> = measured.iter().map(|&m| small_icon_rows_now(ours_cell, image, m, explorer)).collect();
            assert!(want.contains(&ours), "{line}: ours {ours:?}, want one of {want:?}");
            checked += 1;
        };
        let lines: Vec<&str> = ORACLE.lines().collect();
        // Round lv1087: WM_SETFONT after WM_SETFONT; each font's cell
        // there from the rows of the list without theme or images.
        let fonts = [("as made", None), ("WM_SETFONT icon title font", Some(segoe)), ("WM_SETFONT 0", Some(0)), ("WM_SETFONT DEFAULT_GUI_FONT", Some(font_handle(&ctx, "MS Shell Dlg", -11))), ("WM_SETFONT message font", Some(segoe)), ("WM_SETFONT Tahoma -11", Some(font_handle(&ctx, "Tahoma", -11))), ("WM_SETFONT Arial -13", Some(font_handle(&ctx, "Arial", -13))), ("WM_SETFONT Arial -20", Some(font_handle(&ctx, "Arial", -20))), ("WM_SETFONT Segoe UI -12", Some(segoe)), ("WM_SETFONT 0 again", Some(0))];
        let block = |head: &str| -> Vec<&str> { lines.iter().skip_while(|l| **l != head).skip(1).take_while(|l| l.starts_with("    ")).copied().collect() };
        let plain = block("lv1087 LVS_SMALLICON, images 0");
        let cell_of = |step: &str| windows(plain.iter().find(|l| l.trim_start().starts_with(&format!("{step}:"))).unwrap()).0 - 4;
        for explorer in [false, true] {
            for images in [false, true] {
                let head = format!("lv1087 LVS_SMALLICON{}, images {}", if explorer { ", Explorer" } else { "" }, if images { 16 } else { 0 });
                let steps = block(&head);
                assert_eq!(steps.len(), 11, "{head}");
                let lv = make(&ctx, &mut program, explorer, images);
                for (step, font) in fonts {
                    let line = steps.iter().find(|l| l.trim_start().starts_with(&format!("{step}:"))).unwrap();
                    if let Some(font) = font {
                        send(&ctx, &mut program, lv, user::WM_SETFONT, font, 1);
                    }
                    compare(&ctx, &mut program, lv, line, cell_of(step), explorer);
                }
            }
        }
        // Rounds lv1087b and lv1087c: the theme given after the rows were
        // measured ("up") or taken away ("down"), in the list's own font.
        for (at, head) in lines.iter().enumerate() {
            let (round, case) = match head.split_once(' ') {
                Some(("lv1087b", case)) => (2, case),
                Some(("lv1087c", case)) => (3, case),
                _ => continue,
            };
            let up = case.starts_with("up");
            let images = case.contains("images 16");
            let parts: Vec<&str> = case.splitn(3, ", ").collect();
            let lv = make(&ctx, &mut program, !up, images);
            if !up {
                send(&ctx, &mut program, lv, user::WM_SETFONT, 0, 1);
            }
            let list_view = |first: &str| matches!(first, "LVM_SETVIEW list" | "style LVS_LIST");
            if round == 2 {
                theme(&ctx, &mut program, lv, up);
                compare(&ctx, &mut program, lv, lines[at + 1], 15, up);
                act(&ctx, &mut program, lv, parts[2], up);
                compare(&ctx, &mut program, lv, lines[at + 2], 15, up);
            } else {
                let (first, then) = parts[2].split_once(", theme, ").unwrap();
                act(&ctx, &mut program, lv, first, !up);
                if !list_view(first) {
                    compare(&ctx, &mut program, lv, lines[at + 1], 15, !up);
                }
                theme(&ctx, &mut program, lv, up);
                if !list_view(first) {
                    compare(&ctx, &mut program, lv, lines[at + 2], 15, up);
                }
                act(&ctx, &mut program, lv, then, up);
                compare(&ctx, &mut program, lv, lines[at + 3], 15, up);
            }
        }
        // (Four lists of ten steps; 140 cases before and after; 52 before
        // the theme, after it and after the message, but where the first
        // step leaves a list view.)
        assert_eq!(checked, 4 * 10 + 140 * 2 + 52 * 3 - 8 * 2);
    }

    /// #1058 (the same run): Shift with an arrow, End, Home or a click
    /// selects, from the selection mark, the rectangle of the grid's cells
    /// in version 5's icon views, every item between in version 6's.
    /// WinForms' small icons, six items in rows of two (260 x 120) and
    /// five and six in rows of three (380 x 120).
    #[test]
    fn shift_selects_a_rectangle_in_version_5s_icon_views_and_a_range_in_version_6s() {
        const V5: &str = include_str!("testdata/lv1058-windows.txt");
        const V6: &str = include_str!("testdata/lv1058v6-windows.txt");
        // "N selected: a b c; focus F" of a line of the run.
        let selected = |oracle: &str, prefix: &str| -> (Vec<usize>, Option<usize>) {
            let line = oracle.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"));
            let (items, rest) = line[prefix.len()..].split_once(" selected:").unwrap().1.split_once("; focus ").unwrap();
            (items.split_whitespace().map(|i| i.parse().unwrap()).collect(), rest.split(',').next().unwrap().parse().ok())
        };
        let (ctx, mut program, _) = program_list(4, 0);
        let images = image_list_of(&ctx, 0x00AA_1059, 16);
        let list_styled = |ctx: &ApiContext, program: &mut Program, style: u32, width: i32, count: usize| {
            let list = sized_list(ctx, program, style, width, 120);
            listview_proc(ctx, program, list, 0x1003, 1, images);
            for (index, label) in ["One", "Two", "Three", "Four", "Five", "Six"].into_iter().take(count).enumerate() {
                insert_item(ctx, program, list, Some(label), index as u32, 0, 0);
            }
            list
        };
        let list_of = |ctx: &ApiContext, program: &mut Program, width: i32, count: usize| {
            list_styled(ctx, program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, width, count)
        };
        // The mark and the focus on one item, it alone selected.
        let pick = |ctx: &ApiContext, program: &mut Program, list: u32, index: u32| {
            set_item_state(ctx, program, list, u32::MAX, 0, LVIS_SELECTED | LVIS_FOCUSED);
            set_item_state(ctx, program, list, index, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
            listview_proc(ctx, program, list, 0x1043, 0, index);
        };
        let click = |ctx: &ApiContext, program: &mut Program, list: u32, index: usize, keys: u32| {
            let rect = item_rects(ctx, program, list, index).unwrap().icon;
            let point = at((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
            send(ctx, program, list, 0x0201, 1 | keys, point);
            send(ctx, program, list, 0x0202, keys, point);
        };
        for (version, oracle) in [(5, V5), (6, V6)] {
            ctx.shared.borrow_mut().uxtheme.themed = version == 6;
            for (width, count) in [(260, 5), (260, 6), (380, 5), (380, 6)] {
                for mark in 0..3 {
                    let list = list_of(&ctx, &mut program, width, count);
                    pick(&ctx, &mut program, list, mark);
                    key(&ctx, &mut program, list, 0x23, true, false);
                    let prefix = format!("Segoe UI 9, {width} x 120, {count} items, mark {mark}, Shift+End: ");
                    assert_eq!(selection(&ctx, &mut program, list), selected(oracle, &prefix), "version {version}: {prefix}");
                }
            }
            let list = list_styled(&ctx, &mut program, LVS_SMALLICON | 0x40, 260, 6);
            pick(&ctx, &mut program, list, 1);
            key(&ctx, &mut program, list, 0x23, true, false);
            assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "no LVS_AUTOARRANGE, 260 x 120, 6 items, mark 1, Shift+End: "), "version {version}");
            pick(&ctx, &mut program, list, 4);
            key(&ctx, &mut program, list, 0x24, true, false);
            assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "no LVS_AUTOARRANGE, 260 x 120, 6 items, mark 4, Shift+Home: "), "version {version}: Shift+Home");
            let list = list_of(&ctx, &mut program, 260, 6);
            pick(&ctx, &mut program, list, 0);
            key(&ctx, &mut program, list, 0x28, true, false);
            assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "round 2, mark 0, Shift+Down: "), "version {version}: Shift+Down");
            key(&ctx, &mut program, list, 0x27, true, false);
            assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "round 2, then Shift+Right: "), "version {version}: Shift+Right");
            for (first, second) in [(1, 4), (1, 5), (0, 3), (5, 0)] {
                click(&ctx, &mut program, list, first, 0);
                assert_eq!(selection(&ctx, &mut program, list), selected(oracle, &format!("round 2, click {first}: ")), "version {version}");
                click(&ctx, &mut program, list, second, MK_SHIFT);
                let prefix = format!("round 2, click {first}, Shift+click {second}: ");
                assert_eq!(selection(&ctx, &mut program, list), selected(oracle, &prefix), "version {version}: {prefix}");
            }
        }
        // WinForms' own list (140 x 80, one to a row): Shift+End from the
        // first selects all three in both.
        for (version, oracle) in [(5, V5), (6, V6)] {
            ctx.shared.borrow_mut().uxtheme.themed = version == 6;
            let list = sized_list(&ctx, &mut program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, 140, 80);
            listview_proc(&ctx, &mut program, list, 0x1003, 1, images);
            for (index, label) in ["One", "Two", "Three"].into_iter().enumerate() {
                insert_item(&ctx, &mut program, list, Some(label), index as u32, 0, 0);
            }
            pick(&ctx, &mut program, list, 0);
            key(&ctx, &mut program, list, 0x23, true, false);
            assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "WinForms' list, mark 0, Shift+End: "), "version {version}");
        }
    }

    /// #977 (the same run): LVM_SETITEMPOSITION and LVM_SETITEMPOSITION32
    /// move an item to a point (-1,-1 too), TRUE in large and small icons
    /// and in report view (where nothing moves), FALSE in a list and for
    /// no such item. Items added after go to the first free cells;
    /// LVM_ARRANGE and LVS_AUTOARRANGE take the items by their points' rows
    /// (y over the cells' height, toward 0), then x; LVS_ALIGNLEFT by
    /// columns, then y. Six items "item N" in a view 190 x 150, images of
    /// 32 in large icons.
    #[test]
    fn lvm_setitemposition_moves_an_item_and_arranging_goes_by_the_points() {
        const ORACLE: &str = include_str!("testdata/lv977-windows.txt");
        // The points after the moves and the two added, then each item's
        // after LVM_ARRANGE, as Windows had them (`None`: not compared).
        let cases: [(u32, [(i32, i32); 8], [Option<(i32, i32)>; 8]); 4] = [
            (
                LVS_ICON,
                [(21, 2), (100, 50), (3, 4), (-20, 300), (-1, -1), (96, 152), (21, 77), (21, 152)],
                // One to a row: the origin at -27 after the item at -20
                // makes each skip the cell beside the one before (#989).
                [Some((21, 152)), Some((21, 227)), Some((21, 77)), Some((21, 527)), Some((21, 2)), Some((21, 452)), Some((21, 302)), Some((21, 377))],
            ),
            (
                LVS_ICON | LVS_AUTOARRANGE,
                [(21, 77), (96, 77), (96, 2), (96, 152), (21, 2), (21, 152), (21, 227), (96, 227)],
                [Some((21, 77)), Some((96, 77)), Some((96, 2)), Some((96, 152)), Some((21, 2)), Some((21, 152)), Some((21, 227)), Some((96, 227))],
            ),
            (
                LVS_SMALLICON,
                [(0, 0), (100, 50), (3, 4), (-20, 300), (-1, -1), (0, 80), (0, 32), (0, 48)],
                [Some((0, 16)), Some((0, 80)), Some((0, 32)), Some((0, 112)), Some((0, 0)), Some((0, 96)), Some((0, 48)), Some((0, 64))],
            ),
            (
                LVS_ICON | LVS_ALIGNLEFT,
                [(21, 2), (100, 50), (3, 4), (-20, 300), (-1, -1), (396, 2), (171, 2), (246, 2)],
                [Some((96, 2)), Some((321, 2)), Some((171, 2)), Some((246, 2)), Some((21, 2)), Some((546, 2)), Some((396, 2)), Some((471, 2))],
            ),
        ];
        let name = |style: u32| match style {
            LVS_ICON => "LVS_ICON",
            LVS_SMALLICON => "LVS_SMALLICON",
            s if s & LVS_AUTOARRANGE != 0 => "LVS_ICON | LVS_AUTOARRANGE",
            _ => "LVS_ICON | LVS_ALIGNLEFT",
        };
        for (style, added, arranged) in cases {
            let start = ORACLE.find(&format!("\n {}:\n", name(style))).unwrap();
            let part = &ORACLE[start + 2..];
            let part = &part[..part.find("\n LVS_").unwrap_or(part.len())];
            for (index, (x, y)) in added.iter().enumerate() {
                let line = format!("  two items added: item {index}: position 1: {x},{y};");
                assert!(part.contains(&line), "{line}");
            }
            for (index, point) in arranged.iter().enumerate() {
                if let Some((x, y)) = point {
                    let line = format!("  after LVM_ARRANGE: item {index}: position 1: {x},{y};");
                    assert!(part.contains(&line), "{line}");
                }
            }
        }
        for line in ["  after LVM_ARRANGE: item 4: position 1: 21,2;", "  after LVM_ARRANGE: item 2: position 1: 21,77;", "  after LVM_ARRANGE: item 3: position 1: 21,527;"] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let (ctx, mut program, _) = program_list(4, 0);
        for (style, added, arranged) in cases {
            let list = sized_list(&ctx, &mut program, style | LVS_NOCOLUMNHEADER, 190, 150);
            if style & LVS_SMALLICON == 0 {
                listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A9_0020, 32));
            }
            for index in 0..6 {
                insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
            }
            lv_position(&ctx, &mut program, list, 0);
            assert_eq!(set_position(&ctx, &mut program, list, 1, (100, 50)), 1);
            program.write_u32(0x7_0100, 3).unwrap();
            program.write_u32(0x7_0104, 4).unwrap();
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1031, 2, 0x7_0100), 1, "LVM_SETITEMPOSITION32");
            lv_position(&ctx, &mut program, list, 0);
            assert_eq!(set_position(&ctx, &mut program, list, 3, (-20, 300)), 1);
            lv_position(&ctx, &mut program, list, 0);
            assert_eq!(set_position(&ctx, &mut program, list, 4, (-1, -1)), 1);
            lv_position(&ctx, &mut program, list, 0);
            assert_eq!(set_position(&ctx, &mut program, list, 9, (0, 0)), 0, "no such item");
            for index in 6..8 {
                insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
            }
            assert_eq!(core::array::from_fn::<_, 8, _>(|index| lv_position(&ctx, &mut program, list, index as u32).1), added, "{}", name(style));
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1016, 0, 0), 1, "LVM_ARRANGE");
            let after: [(i32, i32); 8] = core::array::from_fn(|index| lv_position(&ctx, &mut program, list, index as u32).1);
            assert_eq!(after.map(Some), arranged, "{}", name(style));
        }
        // A list moves nothing; report view answers TRUE and moves
        // nothing; LVM_ARRANGE answers FALSE in both.
        for (view, answer) in [(LVS_LIST, 0), (LVS_REPORT, 1)] {
            let list = sized_list(&ctx, &mut program, view | LVS_NOCOLUMNHEADER, 190, 150);
            if view == LVS_REPORT {
                fill(&ctx, &mut program, list, &[("", 80)], &[]);
            }
            for index in 0..6 {
                insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
            }
            assert_eq!(set_position(&ctx, &mut program, list, 1, (100, 50)), answer, "view {view}");
            assert_eq!(lv_position(&ctx, &mut program, list, 1).1, if view == LVS_LIST { (0, 16) } else { (2, 16) });
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1016, 0, 0), 0, "LVM_ARRANGE, view {view}");
        }
    }

    /// A list view's state as lv977.c and lv989.c print it, but for its
    /// style, GetScrollInfo's answer and LVM_GETVIEWRECT (#989): its
    /// client area, each bar's range, page and position, and its origin.
    fn lv_state(ctx: &ApiContext, program: &mut Program, list: u32) -> String {
        let (width, height) = client_size(ctx, list);
        let bar = |index: usize| {
            let (min, max, pos, page) = list_bar(ctx, list, index);
            format!("{min}..{max} page {page} pos {pos}")
        };
        let (h, v) = (bar(0), bar(1));
        let (x, y) = lv_origin(ctx, program, list);
        format!("[client {width} x {height}; H {h}; V {v}; origin {x},{y}]")
    }

    /// An oracle's state line as `lv_state` prints it: without the style,
    /// GetScrollInfo's answers and the view rectangle.
    fn oracle_state(line: &str) -> String {
        let Some(start) = line.find(" [style ") else { return line.to_string() };
        let inner = &line[start + 2..line.rfind(']').unwrap()];
        let parts: Vec<String> = inner
            .split("; ")
            .filter(|part| !part.starts_with("view "))
            .map(|part| match part.strip_prefix("style ") {
                Some(rest) => rest[rest.find(' ').unwrap() + 1..].to_string(),
                None if part.starts_with("H ") || part.starts_with("V ") => format!("{}{}", &part[..2], &part[part.find(": ").unwrap() + 2..]),
                None => part.to_string(),
            })
            .collect();
        format!("{} [{}]", &line[..start], parts.join("; "))
    }

    /// The labels as wide as Windows' system font has them (#989): the
    /// test's font is not it ("item 3" 28 wide, Windows' 33), and where
    /// the items reach moves the origin. Each label one line, its text
    /// and 4 wide; the bars follow.
    fn windows_labels(ctx: &ApiContext, program: &mut Program, list: u32, widths: &[i32]) {
        let font = ListFont::of(ctx, list);
        with_list(ctx, list, |kept| {
            kept.widths = Some((font.handle, widths.to_vec()));
            kept.boxes = Some((font.handle, widths.iter().map(|&width| LabelBox { width: width + 4, folded: 1, lines: 1 }).collect()));
        });
        sync_list_scroll(ctx, program, list);
    }

    /// LVM_SETITEMPOSITION32.
    fn set_position32(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, (x, y): (i32, i32)) {
        program.write_u32(0x7_0100, x as u32).unwrap();
        program.write_u32(0x7_0104, y as u32).unwrap();
        assert_eq!(listview_proc(ctx, program, list, 0x1031, index, 0x7_0100), 1);
    }

    /// The lines lv989.c prints of a list's state and its items' points.
    fn lv989_lines(ctx: &ApiContext, program: &mut Program, list: u32, what: &str, count: u32) -> [String; 2] {
        let state = format!("  {what}: {}", lv_state(ctx, program, list));
        let points: Vec<String> = (0..count).map(|index| lv_position(ctx, program, list, index).1).map(|(x, y)| format!("{x},{y}")).collect();
        [state, format!("  {what}: points {}", points.join(" "))]
    }

    /// The lines of `section` of lv989-windows.txt (from its title to
    /// the next title), the states as `oracle_state` gives them.
    fn lv989_section(title: &str) -> Vec<String> {
        const ORACLE: &str = include_str!("testdata/lv989-windows.txt");
        let lines: Vec<&str> = ORACLE.lines().collect();
        let start = lines.iter().position(|line| line.starts_with(title)).unwrap_or_else(|| panic!("{title}"));
        lines[start + 1..].iter().take_while(|line| line.starts_with(' ')).map(|line| oracle_state(line)).collect()
    }

    /// Where two lists of lines part, if they do.
    fn first_difference(otw: &[String], windows: &[String]) -> Option<String> {
        let at = otw.iter().zip(windows).position(|(a, b)| a != b).or((otw.len() != windows.len()).then(|| otw.len().min(windows.len())))?;
        Some(format!("line {at}:\n  OTW:     {:?}\n  Windows: {:?}", otw.get(at), windows.get(at)))
    }

    /// #989 (Windows Server 2022 and 2025, windows-oracle run 50504499585
    /// of scripts/windows-oracle/lv989.c, kept as
    /// testdata/lv989-windows.txt; the two the same): large and small
    /// icons' view rectangle is their items' bounds and the origin, taken
    /// again when an item moves, and the bars count from its left and top.
    /// An item at -20,2 among large icons of 75 (bounds from -28) gives a
    /// view 166 wide that fits the client area but reaches left of it:
    /// SB_HORZ 0..165 page 166, not shown, and the origin goes to -28; one
    /// at -50,2 needs the bar, 0..195 page 169, whose last position, 27,
    /// leaves the origin at -31. The origin stays where it is when the
    /// item comes back (the view then from -31, the bar 0..0 page 1, or
    /// as it was set when never shown), LVM_SCROLL and the bars move it
    /// from there, LVM_ARRANGE arranges from it.
    #[test]
    fn icons_left_of_or_above_0_move_the_origin_there() {
        let (ctx, mut program, _) = program_list(4, 0);
        let mut otw = Vec::new();
        let mut windows = Vec::new();
        for (title, style, width, height) in [(" LVS_ICON 190 x 150:", LVS_ICON, 190, 150), (" LVS_ICON 400 x 300:", LVS_ICON, 400, 300), (" LVS_SMALLICON 190 x 150:", LVS_SMALLICON, 190, 150), (" LVS_SMALLICON 400 x 300:", LVS_SMALLICON, 400, 300)] {
            let section = lv989_section("an item left of 0 and back");
            let start = section.iter().position(|line| line == title).unwrap();
            windows.extend(section[start + 1..].iter().take_while(|line| line.starts_with("  ")).cloned());
            let list = sized_list(&ctx, &mut program, style, width, height);
            if style == LVS_ICON {
                listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A9_0020, 32));
            }
            for index in 0..6 {
                insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
            }
            windows_labels(&ctx, &mut program, list, &[33; 6]);
            otw.extend(lv989_lines(&ctx, &mut program, list, "before", 6));
            for (x, y) in [(-20, 2), (-50, 2), (-10, -30), (30, 2), (300, 2), (150, 200), (-30, -10)] {
                set_position32(&ctx, &mut program, list, 3, (x, y));
                otw.extend(lv989_lines(&ctx, &mut program, list, &format!("item 3 at {x},{y}"), 6));
            }
            listview_proc(&ctx, &mut program, list, 0x1014, 5, 5);
            otw.extend(lv989_lines(&ctx, &mut program, list, "LVM_SCROLL 5,5", 6));
            listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
            listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
            otw.extend(lv989_lines(&ctx, &mut program, list, "SB_LEFT, SB_TOP", 6));
            set_position32(&ctx, &mut program, list, 3, (96, 2));
            otw.extend(lv989_lines(&ctx, &mut program, list, "item 3 at 96,2", 6));
            listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
            otw.extend(lv989_lines(&ctx, &mut program, list, "arranged", 6));
        }
        // LVS_NOLABELWRAP: a label of 111 centred on a cell of 43 from 0
        // starts at -34, and the origin with it; arranged, "x" goes under
        // it, the cells beside it overlapping it.
        windows.extend(lv989_section("LVS_NOLABELWRAP"));
        let list = sized_list(&ctx, &mut program, LVS_ICON | LVS_NOLABELWRAP, 150, 100);
        insert_item(&ctx, &mut program, list, Some("wide label number 0"), 0, 0, 0);
        windows_labels(&ctx, &mut program, list, &[107]);
        otw.extend(lv989_lines(&ctx, &mut program, list, "one", 1));
        for (x, y) in [(60, 2), (21, 2)] {
            set_position32(&ctx, &mut program, list, 0, (x, y));
            otw.extend(lv989_lines(&ctx, &mut program, list, &format!("at {x},{y}"), 1));
        }
        insert_item(&ctx, &mut program, list, Some("x"), 1, 0, 0);
        windows_labels(&ctx, &mut program, list, &[107, 5]);
        otw.extend(lv989_lines(&ctx, &mut program, list, "and x", 2));
        listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
        otw.extend(lv989_lines(&ctx, &mut program, list, "arranged", 2));
        assert_eq!(first_difference(&otw, &windows), None);
    }

    /// #989 (the same run): LVM_ARRANGE puts an item in each cell from the
    /// first but one that overlaps the item placed before it as that one
    /// shows, scrolled by the origin: with the origin at -28 (an item
    /// moved to -20 among large icons of 75) every other cell, at -13 (an
    /// item at -5) none. Six large icons in views 190, 250, 320 and 400
    /// wide, one moved to a point left of or above 0.
    #[test]
    fn arranging_skips_the_cells_the_item_before_shows_on() {
        let (ctx, mut program, _) = program_list(4, 0);
        let section = lv989_section("LVM_ARRANGE after an item at a negative point");
        let mut otw = Vec::new();
        let mut windows = Vec::new();
        let mut cases = 0;
        for (at, title) in section.iter().enumerate().filter(|(_, line)| !line.starts_with("  ")) {
            // " W x H, item 3 at X,Y:"
            let numbers: Vec<i32> = title.trim().trim_end_matches(':').replace(" x ", " ").replace(", item 3 at ", " ").replace(',', " ").split(' ').map(|n| n.parse().unwrap()).collect();
            let [width, height, x, y] = numbers[..] else { panic!("{title}") };
            windows.extend(section[at + 1..].iter().take_while(|line| line.starts_with("  ")).cloned());
            let list = sized_list(&ctx, &mut program, LVS_ICON, width, height);
            listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A9_0020, 32));
            for index in 0..6 {
                insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
            }
            otw.extend(lv989_lines(&ctx, &mut program, list, "before", 6));
            set_position32(&ctx, &mut program, list, 3, (x, y));
            otw.extend(lv989_lines(&ctx, &mut program, list, "moved", 6));
            listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
            otw.extend(lv989_lines(&ctx, &mut program, list, "arranged", 6));
            listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
            otw.extend(lv989_lines(&ctx, &mut program, list, "arranged again", 6));
            listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
            listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
            listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
            otw.extend(lv989_lines(&ctx, &mut program, list, "SB_LEFT, SB_TOP, arranged", 6));
            cases += 1;
        }
        assert_eq!(cases, 16);
        assert_eq!(first_difference(&otw, &windows), None);
    }

    /// #989 (the same run): LVM_ARRANGE(LVA_SNAPTOGRID) moves each item to
    /// its nearest cell, half a cell or more rounding away from 0, in the
    /// order arranging takes them; one that finds the one before it in
    /// its row there or further on goes to the cell after it, past the
    /// client area too (an item at 30,5 sends the ones at 64,2 and 107,2
    /// on to 107,2 and 150,2); the bars stay as they were. Six items
    /// "item N" in a view 150 x 100, arranged, then items moved: large
    /// icons, LVS_ALIGNLEFT, small icons and LVS_AUTOARRANGE.
    #[test]
    fn lva_snaptogrid_moves_each_item_to_its_nearest_cell() {
        let (ctx, mut program, _) = program_list(4, 0);
        let section = lv989_section("LVA_SNAPTOGRID");
        let mut otw = Vec::new();
        let mut windows = Vec::new();
        for (at, title) in section.iter().enumerate().filter(|(_, line)| !line.starts_with("  ")) {
            // " STYLE, I at X,Y, I at X,Y:"
            let mut parts = title.trim().trim_end_matches(':').split(", ");
            let style = match parts.next().unwrap() {
                "LVS_ICON" => LVS_ICON,
                "LVS_ICON | LVS_ALIGNLEFT" => LVS_ICON | LVS_ALIGNLEFT,
                "LVS_ICON | LVS_AUTOARRANGE" => LVS_ICON | LVS_AUTOARRANGE,
                "LVS_SMALLICON" => LVS_SMALLICON,
                other => panic!("{other}"),
            };
            let moves: Vec<(u32, i32, i32)> = parts
                .map(|part| {
                    let (index, point) = part.split_once(" at ").unwrap();
                    let (x, y) = point.split_once(',').unwrap();
                    (index.parse().unwrap(), x.parse().unwrap(), y.parse().unwrap())
                })
                .collect();
            windows.extend(section[at + 1..].iter().take_while(|line| line.starts_with("  ")).filter(|line| !line.contains(" answers ")).cloned());
            let list = sized_list(&ctx, &mut program, style, 150, 100);
            for index in 0..6 {
                insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
            }
            windows_labels(&ctx, &mut program, list, &[33; 6]);
            listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
            for (index, x, y) in moves {
                set_position32(&ctx, &mut program, list, index, (x, y));
            }
            otw.extend(lv989_lines(&ctx, &mut program, list, "moved", 6));
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1016, LVA_SNAPTOGRID, 0), 1, "{title}");
            otw.extend(lv989_lines(&ctx, &mut program, list, "snapped", 6));
        }
        assert_eq!(windows.len(), 96);
        assert_eq!(first_difference(&otw, &windows), None);
    }

    /// #976 (Windows, lvicon927.c, run 50481418143): small icons are 96
    /// and their image apart until the view leaves large icons, which
    /// measures them: the small images, the widest label and 12 (67 x 17
    /// with images of 16 and labels of 39; 51 x 16 with none), what
    /// LVM_GETITEMSPACING(TRUE) answers from then on. Large icons to
    /// small ones (and back) lay the items out again from the first
    /// cell; report view and back keeps their places.
    #[test]
    fn small_icons_are_measured_when_the_view_leaves_large_icons() {
        const ORACLE: &str = include_str!("testdata/lvicon927-windows.txt");
        for line in [
            "  LVS_ICON: count 12, per page 12, top index 0, column width 0, spacing 75 x 75 (small 112 x 17),",
            "  LVS_SMALLICON: count 12, per page 12, top index 0, column width 0, spacing 75 x 75 (small 67 x 17),",
            "  LVS_SMALLICON: item 1: bounds 0 17 53 34 icon 0 17 16 34 label 16 17 53 34 select 0 17 53 34\n",
            "  300 x 100, after report view and back: count 30, per page 30, top index 0, column width 0, spacing 43 x 43 (small 51 x 16),",
            "  300 x 100, after report view and back: item 2: bounds 3 43 40 66 icon 13 43 29 47 label 3 49 40 66 select 3 43 40 66\n",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let (ctx, mut program, _) = program_list(4, 0);
        let pair = |x: i32, y: i32| (x as u32) | (y as u32) << 16;
        let list = small_list(&ctx, &mut program, LVS_ICON);
        listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A9_0120, 32));
        listview_proc(&ctx, &mut program, list, 0x1003, 1, image_list_of(&ctx, 0x00A9_0110, 16));
        for index in 0..12 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        let widest = (0..12).map(|index| ListFont::of(&ctx, list).line_width(&units(&format!("item {index}")))).max().unwrap();
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 1, 0), pair(112, 17), "before");
        assert_eq!(lv_position(&ctx, &mut program, list, 1).1, (21, 77));
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_SMALLICON, 0);
        let column = 16 + widest + 12;
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 1, 0), pair(column, 17), "measured");
        let per_row = client_size(&ctx, list).0 / column;
        let second = if per_row > 1 { (column, 0) } else { (0, 17) };
        assert_eq!([0, 1].map(|index| lv_position(&ctx, &mut program, list, index).1), [(0, 0), second], "from the first cell");
        assert_eq!(lv_rect(&ctx, &mut program, list, 0, 0), (0, 0, 16 + widest.min(ListFont::of(&ctx, list).line_width(&units("item 0"))) + 4, 17));
        // Back to large icons: from the first cell again.
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_ICON, 0);
        assert_eq!(lv_position(&ctx, &mut program, list, 1).1, (21, 77));
        // Report view and back: the places stay; no small images: the
        // widest label and 12.
        let list = sized_list(&ctx, &mut program, LVS_ICON, 300, 100);
        for index in 0..30 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        set_position(&ctx, &mut program, list, 2, (150, 45));
        let before: Vec<(i32, i32)> = (0..30).map(|index| lv_position(&ctx, &mut program, list, index).1).collect();
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_REPORT, 0);
        listview_proc(&ctx, &mut program, list, 0x108E, LVS_ICON, 0);
        let widest = (0..30).map(|index| ListFont::of(&ctx, list).line_width(&units(&format!("item {index}")))).max().unwrap();
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 1, 0), pair(widest + 12, 16));
        assert_eq!((0..30).map(|index| lv_position(&ctx, &mut program, list, index).1).collect::<Vec<_>>(), before);
    }

    /// #975 (Windows, lv977.c, run 50496805347): a large icon's label
    /// stays on one line, its text and 4 wide, while its text is no
    /// wider than the spacing less 4; wider, it breaks into lines of that
    /// room as DrawText's DT_WORDBREAK | DT_EDITCONTROL does (a word
    /// wider than the room in pieces), as wide as its widest line and 4,
    /// shown on 2 lines unless its item has the focus (all of them, 15
    /// apart, a label of n lines n * 15 + 2 high), and a single word that
    /// does not fit on one line, cut, unless focused. LVS_NOLABELWRAP
    /// keeps every label on one line of its whole width, 15 high.
    #[test]
    fn large_icons_labels_break_into_lines() {
        const ORACLE: &str = include_str!("testdata/lv977-windows.txt");
        for line in [
            "  \"item 10\" (extent 39, DrawText in 39: 39 x 15): bounds 0 0 43 23 label 0 6 43 23\n",
            "  \"wide label\" (extent 53, DrawText in 39: 25 x 30): bounds 50 0 79 38 label 50 6 79 38\n",
            "  \"one two three four five six seven\" (extent 169, DrawText in 39: 35 x 90): bounds 260 0 299 38 label 260 6 299 38\n",
            "  focused \"one two three four five six seven\": bounds 260 0 299 98 label 260 6 299 98\n",
            "  \"averyveryverylongsinglewordlabel0\" (extent 185, DrawText in 39: 185 x 15): bounds 344 0 387 23 label 344 6 387 23\n",
            "  focused \"averyveryverylongsinglewordlabel0\": bounds 344 0 387 83 label 344 6 387 83\n",
            "  \"x\" (extent 5, DrawText in 39: 5 x 15): bounds 13 43 29 66 label 17 49 26 66\n",
            "  \"one two three four five six seven\" (extent 169, DrawText in 116: 98 x 30): bounds 9 120 111 158 label 9 126 111 158\n",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        const NOWRAP: &str = include_str!("testdata/lvicon927-windows.txt");
        assert!(NOWRAP.contains("  1 item \"wide label number 0\": item 0: bounds 0 0 111 21 icon 47 0 63 4 label 0 6 111 21 select 0 0 111 21\n"));
        let (ctx, mut program, _) = program_list(4, 0);
        let labels = ["item 10", "wide label", "one two three four five six seven", "averyveryverylongsinglewordlabel0", "x"];
        // Each label's rectangle (left, top, width, height) at a spacing,
        // the first focused or not, with or without LVS_NOLABELWRAP.
        let measure = |program: &mut Program, spacing: i32, focused: Option<u32>, style: u32| -> Vec<(i32, i32, i32, i32)> {
            let list = sized_list(&ctx, program, LVS_ICON | style, 400, 300);
            listview_proc(&ctx, program, list, 0x1035, 0, (spacing as u32) | (spacing as u32) << 16);
            for (index, label) in labels.iter().enumerate() {
                let state = if focused == Some(index as u32) { LVIS_FOCUSED } else { 0 };
                insert_item(&ctx, program, list, Some(label), index as u32, 0, state);
            }
            ctx.shared.borrow_mut().gui.focus_hwnd = if focused.is_some() { list } else { 0 };
            (0..labels.len() as u32).map(|index| {
                let (left, top, right, bottom) = lv_rect(&ctx, program, list, index, 2);
                (left, top, right - left, bottom - top)
            }).collect()
        };
        let font = ListFont::of(&ctx, PARENT);
        let width = |text: &str| font.line_width(&units(text));
        let pieces = |text: &str, room: i32| crate::win32::controls::wrapped_extent(&|piece: &[u16]| if piece.is_empty() { 0 } else { font.line_width(piece) }, &units(text), room);
        let plain = measure(&mut program, 43, None, 0);
        // On one line: the text and 4, a row and a pixel high, in the
        // middle of the image (no image list: a cell's 21).
        assert!(width("item 10") <= 39 && width("x") <= 39);
        assert_eq!(plain[0], (21 - (width("item 10") + 4) / 2, 6, width("item 10") + 4, 17));
        assert_eq!(plain[4].2, width("x") + 4);
        // Broken: the widest line and 4, on two lines.
        for index in [1, 2] {
            assert!(width(labels[index]) > 39);
            assert_eq!(plain[index].2..=plain[index].3, pieces(labels[index], 39).0 + 4..=32, "{}", labels[index]);
        }
        // One word: one line, as wide as its widest piece and 4.
        assert_eq!(plain[3].2..=plain[3].3, pieces(labels[3], 39).0 + 4..=17);
        // Focused: all its lines.
        for index in [2, 3] {
            let lines = pieces(labels[index], 39).1;
            assert!(lines > 2, "{}", labels[index]);
            assert_eq!(measure(&mut program, 43, Some(index as u32), 0)[index].3, lines * 15 + 2, "{}", labels[index]);
        }
        // Not focused while the list has no focus.
        let list = sized_list(&ctx, &mut program, LVS_ICON, 400, 300);
        insert_item(&ctx, &mut program, list, Some(labels[2]), 0, 0, LVIS_FOCUSED);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0;
        assert_eq!(lv_rect(&ctx, &mut program, list, 0, 2).3 - lv_rect(&ctx, &mut program, list, 0, 2).1, 32);
        // A spacing of 120: room for 116.
        let wide = measure(&mut program, 120, None, 0);
        assert_eq!((wide[1].2, wide[1].3), (width(labels[1]) + 4, 17));
        assert_eq!((wide[2].2, wide[2].3), (pieces(labels[2], 116).0 + 4, 15 * pieces(labels[2], 116).1.min(2) + 2));
        // LVS_NOLABELWRAP: one line, the whole text.
        let nowrap = measure(&mut program, 43, None, LVS_NOLABELWRAP);
        assert_eq!((nowrap[2].2, nowrap[2].3), (width(labels[2]) + 4, 15));
        assert_eq!((nowrap[3].2, nowrap[3].3), (width(labels[3]) + 4, 15));
    }

    /// #975: a broken label is drawn line by line, 15 apart, from where
    /// one line's text would be; not focused, its second line ends the
    /// rest of the text cut with "...".
    #[test]
    fn a_broken_label_is_drawn_line_by_line() {
        let (ctx, mut program, _) = program_list(4, 0);
        let text = "one two three four five six seven";
        let list = sized_list(&ctx, &mut program, LVS_ICON, 400, 300);
        insert_item(&ctx, &mut program, list, Some(text), 0, 0, LVIS_FOCUSED);
        let font = ListFont::of(&ctx, list);
        let lines_of = |focused: bool| {
            ctx.shared.borrow_mut().gui.focus_hwnd = if focused { list } else { 0 };
            let widths = [font.line_width(&units(text))];
            let layout = IconLayout::of(&ctx, list, LVS_ICON, &font, &widths);
            let rects = layout.item(0, widths[0]);
            let lines = layout.label_lines(0, &units(text), &font);
            (rects, icon_texts(&font, &[(lines, rects, false)], focused))
        };
        let (rects, texts) = lines_of(true);
        let room = rects.label.width() - 4;
        assert!(texts.len() > 2 && texts.iter().all(|t| font.line_width(&t.text) <= room), "{:?}", texts.iter().map(|t| String::from_utf16_lossy(&t.text)).collect::<Vec<_>>());
        assert_eq!(texts.iter().map(|t| t.y - rects.label.top).collect::<Vec<_>>(), (0..texts.len() as i32).map(|n| 1 + 15 * n).collect::<Vec<_>>());
        assert_eq!(rects.label.height(), texts.len() as i32 * 15 + 2);
        assert_eq!(texts.iter().map(|t| String::from_utf16_lossy(&t.text)).collect::<Vec<_>>().join(" "), text);
        let (rects, texts) = lines_of(false);
        assert_eq!((texts.len(), rects.label.height()), (2, 32));
        assert!(String::from_utf16_lossy(&texts[1].text).ends_with("..."));
        assert!(texts.iter().all(|t| t.x == rects.label.left + 2 && t.clip == rects.label));
    }

    /// #978 (Windows, lvicon927.c, run 50481418143): a bar of large or
    /// small icons that is not shown, and never was, keeps a window's
    /// first range, 0..100 with no page, and scrolls the view by it
    /// (twelve small icons in a column beside the vertical bar:
    /// WM_HSCROLL SB_LINERIGHT goes 21 across, SB_PAGERIGHT no further,
    /// SB_RIGHT to 100, SB_LINELEFT back to 79); LVM_GETTOPINDEX of icons
    /// is 0 however they are scrolled. LVM_SCROLL after the program's own
    /// SetScrollInfo goes back as far as the bar does, and on no further
    /// than the bar's last position (lv977.c's LVM_ENSUREVISIBLE: the
    /// same run as above).
    #[test]
    fn icons_scroll_by_a_bar_not_shown_and_lvm_scroll_stops_at_the_last_position() {
        const ORACLE: &str = include_str!("testdata/lvicon927-windows.txt");
        const LV977: &str = include_str!("testdata/lv977-windows.txt");
        for line in [
            "  12 items: style 50200002, client 129 x 96; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..193 page 96 pos 0\n",
            "   WM_HSCROLL SB_LINERIGHT: origin 1: 21,0, top index 0, SB_HORZ pos 21, SB_VERT pos 0; item 0 bounds -21 0 16 16\n",
            "   WM_HSCROLL SB_PAGERIGHT: origin 1: 21,0, top index 0, SB_HORZ pos 21, SB_VERT pos 0; item 0 bounds -21 0 16 16\n",
            "   WM_HSCROLL SB_RIGHT: origin 1: 100,0, top index 0, SB_HORZ pos 100, SB_VERT pos 0; item 0 bounds -100 0 -63 16\n",
            "   WM_HSCROLL SB_LINELEFT: origin 1: 79,0, top index 0, SB_HORZ pos 79, SB_VERT pos 0; item 0 bounds -79 0 -42 16\n",
            "   then SB_LINEDOWN: origin 1: 0,-29, top index 0, SB_HORZ pos 0, SB_VERT pos 21; item 0 bounds 3 29 40 52\n",
            "   then LVM_SCROLL 0,-500: origin 1: 0,-50, top index 0, SB_HORZ pos 0, SB_VERT pos 0; item 0 bounds 3 50 40 73\n",
            "   then LVM_SCROLL 0,5000: origin 1: 0,333, top index 0, SB_HORZ pos 0, SB_VERT pos 333; item 0 bounds 3 -333 40 -310\n",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        assert!(LV977.contains("  LVM_ENSUREVISIBLE 29: [style 50300000 client 129 x 79; H 1: 0..130 page 129 pos 0; V 1: 0..411 page 79 pos 331; origin 0,331]\n"));
        let (ctx, mut program, _) = program_list(4, 0);
        let list = small_list(&ctx, &mut program, LVS_SMALLICON);
        for index in 0..12 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        assert_eq!((list_bars(&ctx, list), list_bar(&ctx, list, 0)), (user::WS_VSCROLL, (0, 100, 0, 0)));
        for (code, to) in [(1, 21), (3, 21), (7, 100), (0, 79), (6, 0)] {
            listview_proc(&ctx, &mut program, list, 0x0114, code, 0);
            assert_eq!((list_bar(&ctx, list, 0).2, lv_origin(&ctx, &mut program, list), lv_rect(&ctx, &mut program, list, 0, 0).0), (to, (to, 0), -to), "WM_HSCROLL code {code}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1027, 0, 0), 0, "LVM_GETTOPINDEX");
        }
        // A bar that was shown and is no longer: 0..0 with a page of 1,
        // which goes nowhere.
        let large = small_list(&ctx, &mut program, LVS_ICON);
        for index in 0..30 {
            insert_item(&ctx, &mut program, large, Some(if index == 29 { "item 29x" } else { "i" }), index, 0, 0);
        }
        assert_eq!(list_bars(&ctx, large), user::WS_VSCROLL | user::WS_HSCROLL);
        user::set_window_pos(&ctx, &mut program, large, 0, 10, 10, 300, 100, 0x14);
        assert_eq!((list_bars(&ctx, large), list_bar(&ctx, large, 0)), (user::WS_VSCROLL, (0, 0, 0, 1)));
        listview_proc(&ctx, &mut program, large, 0x0114, 7, 0);
        assert_eq!(lv_origin(&ctx, &mut program, large), (0, 0));
        // LVM_SCROLL: 29 above the items with the bar at 21 (the
        // program's own SetScrollInfo to 50, then up and down), back as
        // far as the bar goes, then down to its last position.
        let list = small_list(&ctx, &mut program, LVS_ICON);
        for index in 0..30 {
            insert_item(&ctx, &mut program, list, Some(if index == 29 { "item 29x" } else { "i" }), index, 0, 0);
        }
        assert_eq!(list_bars(&ctx, list), user::WS_VSCROLL | user::WS_HSCROLL);
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[1].2 = 50;
        for code in [0, 0, 2, 1] {
            listview_proc(&ctx, &mut program, list, 0x0115, code, 0);
        }
        assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (21, (0, -29)));
        listview_proc(&ctx, &mut program, list, 0x1014, 0, -500i32 as u32);
        assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (0, (0, -50)));
        listview_proc(&ctx, &mut program, list, 0x1014, 0, 5000);
        assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (333, (0, 333)));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1027, 0, 0), 0, "LVM_GETTOPINDEX");
    }

    /// #977 (the same run): an item moved before any item has its place
    /// keeps the point it was given, and the others take the first free
    /// cells (Windows' first of three moved to 100,50 while the view was
    /// hidden: the others at 21,2 and 64,2); an item moved out of its
    /// row is arranged by its new point (0 moved to 90,60 and 5 to 0,0
    /// in rows of three: 5, 1, 2, 3, 4, 0).
    #[test]
    fn a_moved_item_keeps_its_point_and_is_arranged_by_it() {
        const ORACLE: &str = include_str!("testdata/lv977-windows.txt");
        for line in [
            "  shown: item 0: position 1: 100,50;",
            "  shown: item 1: position 1: 21,2;",
            "  shown: item 2: position 1: 64,2;",
            "  after LVM_ARRANGE: item 0: position 1: 107,45;",
            "  after LVM_ARRANGE: item 5: position 1: 21,2;",
            "  after LVM_ARRANGE: item 3: position 1: 21,45;",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let (ctx, mut program, _) = program_list(4, 0);
        let list = sized_list(&ctx, &mut program, LVS_ICON, 190, 150);
        for index in 0..3 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        assert_eq!(set_position(&ctx, &mut program, list, 0, (100, 50)), 1);
        assert_eq!([0, 1, 2].map(|index| lv_position(&ctx, &mut program, list, index).1), [(100, 50), (21, 2), (64, 2)]);
        let list = sized_list(&ctx, &mut program, LVS_ICON, 150, 100);
        for index in 0..6 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        // (Labels as wide as Windows': the one at 0,0 reaches left of the
        // client area, so the origin comes to -1, #989.)
        windows_labels(&ctx, &mut program, list, &[33; 6]);
        lv_position(&ctx, &mut program, list, 0);
        set_position(&ctx, &mut program, list, 0, (90, 60));
        set_position(&ctx, &mut program, list, 5, (0, 0));
        // (#989: the view from -18 as wide as the client area and reaching
        // past it brings the bar; the origin at -1, the bar's last; both
        // bars gone after LVM_ARRANGE leave none.)
        let states = ["  0 at 90,60 and 5 at 0,0: [client 129 x 79; H 0..145 page 129 pos 17; V 0..84 page 79 pos 2; origin -1,0]", "  after LVM_ARRANGE: [client 146 x 96; H 0..0 page 0 pos 0; V 0..0 page 0 pos 0; origin -1,0]"];
        for line in states {
            assert!(ORACLE.lines().any(|oracle| oracle_state(oracle) == line), "{line}");
        }
        assert_eq!(format!("  0 at 90,60 and 5 at 0,0: {}", lv_state(&ctx, &mut program, list)), states[0]);
        listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
        let after: [(i32, i32); 6] = core::array::from_fn(|index| lv_position(&ctx, &mut program, list, index as u32).1);
        assert_eq!(after, [(107, 45), (64, 2), (107, 2), (21, 45), (64, 45), (21, 2)]);
        assert_eq!(format!("  after LVM_ARRANGE: {}", lv_state(&ctx, &mut program, list)), states[1]);
    }

    /// #927 (Windows Server 2022 and 2025, windows-oracle runs
    /// 50468784227 of wrap897.c and 50481418143 of lvicon927.c): large
    /// icons 150 x 100 with WS_EX_CLIENTEDGE and no image list are three
    /// to a row of 43 (the client area without its vertical bar: 146).
    /// Six have no bar, seven the vertical one (0..110 page 96: to 2
    /// under the last item's bottom); 30 whose last label is as wide as
    /// its cell end at 131 by 412, 2 past the client area beside the
    /// bar, so the horizontal bar comes too: SB_HORZ 0..130 page 129,
    /// SB_VERT 0..411 page 79. A line is 21 either way (half the
    /// spacing), a page the client area; the thumb goes where the bar's
    /// track position says; a notch of the wheel is 2 lines with a page
    /// of 79; LVM_ENSUREVISIBLE puts the last item's bottom on the
    /// client's and one above it at the top; LVM_SCROLL is pixels. The
    /// view goes as far as its bar does, from where it is: after the
    /// program's own SetScrollInfo (pos 50) a line down gives 71 with
    /// the view 21 down, and the thumb dragged to the top leaves the
    /// view 50 above its items (LVM_GETORIGIN's y -50). The icons keep
    /// their places when the view is made 300 wide (SB_VERT still
    /// 0..411), but with LVS_AUTOARRANGE (six to a row: 0..196) or
    /// after LVM_ARRANGE. With LVS_ALIGNLEFT they go down, two to a
    /// column, and the view scrolls across (SB_HORZ 0..646 page 146).
    #[test]
    fn large_icons_scroll_both_ways_and_keep_their_places() {
        const WRAP: &str = include_str!("../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
        const ORACLE: &str = include_str!("testdata/lvicon927-windows.txt");
        for line in [
            "  6 items: style 50000000, client 146 x 96 at 2,2; SB_HORZ 0: 0..0 page 0 pos 0; SB_VERT 0: 0..0 page 0 pos 0\n",
            "  7 items: style 50200000, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..110 page 96 pos 0\n",
            "  30 items: count 30, per page 30, top index 0, spacing 43 x 43 (small 96 x 16), origin 1: 0,0, view rect 1: 0 0 131 412; item 0: bounds 3 0 40 23 icon 13 0 29 4 label 3 6 40 23; item 1: bounds 46 0 83 23; item 4: bounds 46 43 83 66; item 29: bounds 86 387 129 410\n",
            "   WM_VSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 21, track pos 21, top index 0, origin 0,21\n",
            "   WM_VSCROLL code 3, the message's position 0; the bar's pos 21, track pos 21; after it pos 100, track pos 100, top index 0, origin 0,100\n",
            "   WM_VSCROLL code 5, the message's position 200; the bar's pos 100, track pos 100; after it pos 100, track pos 100, top index 0, origin 0,100\n",
            "   WM_VSCROLL code 7, the message's position 0; the bar's pos 100, track pos 100; after it pos 333, track pos 333, top index 0, origin 0,333\n",
            "   WM_VSCROLL code 0, the message's position 0; the bar's pos 333, track pos 333; after it pos 312, track pos 312, top index 0, origin 0,312\n",
            "   WM_VSCROLL code 2, the message's position 0; the bar's pos 312, track pos 312; after it pos 233, track pos 233, top index 0, origin 0,233\n",
            "  after LVM_ENSUREVISIBLE 29: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 331\n",
            "  after LVM_ENSUREVISIBLE 13: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 172\n",
            "  after LVM_SCROLL 0,40: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 40\n",
            "  after a wheel notch down: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 42\n",
            "  then SB_LINEDOWN: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 71\n",
            "   WM_VSCROLL code 5, the message's position 178; the bar's pos 0, track pos 178; after it pos 178, track pos 178,",
            "  LVS_ALIGNLEFT, 30 items: style 50100800, client 146 x 79 at 2,2; SB_HORZ 1: 0..646 page 146 pos 0; SB_VERT 1: 0..100 page 0 pos 0\n",
            "  LVS_ALIGNLEFT, 30 items: count 30, per page 30, top index 0, spacing 43 x 43 (small 96 x 16), origin 1: 0,0, view rect 1: 0 0 647 79; item 0: bounds 3 0 40 23 icon 13 0 29 4 label 3 6 40 23; item 1: bounds 3 43 40 66; item 4: bounds 89 0 126 23; item 29: bounds 602 43 645 66\n",
        ] {
            assert!(WRAP.contains(line), "{line}");
        }
        for line in [
            "  30 items: style 50300000, client 129 x 79; SB_HORZ 1: 0..130 page 129 pos 0; SB_VERT 1: 0..411 page 79 pos 0\n",
            "   WM_HSCROLL SB_LINERIGHT: origin 1: 2,0, top index 0, SB_HORZ pos 2, SB_VERT pos 0; item 0 bounds 1 0 38 23\n",
            "  300 x 100: style 50200000, client 279 x 96; SB_HORZ 1: 0..0 page 1 pos 0; SB_VERT 1: 0..411 page 96 pos 0\n",
            "  300 x 100: item 29: bounds 86 387 129 410 icon 99 387 115 391 label 86 393 129 410 select 86 387 129 410\n",
            "  300 x 100: style 50200100, client 279 x 96; SB_HORZ 1: 0..0 page 1 pos 0; SB_VERT 1: 0..196 page 96 pos 0\n",
            "  300 x 100: item 29: bounds 215 172 258 195 icon 228 172 244 176 label 215 178 258 195 select 215 172 258 195\n",
            "  100 x 100: style 50300100, client 79 x 79; SB_HORZ 1: 0..87 page 79 pos 0; SB_VERT 1: 0..626 page 79 pos 0\n",
            "  100 x 100: item 29: bounds 43 602 86 625 icon 56 602 72 606 label 43 608 86 625 select 43 602 86 625\n",
            "   SetScrollInfo(SB_VERT, pos 50): origin 1: 0,0, top index 0, SB_HORZ pos 0, SB_VERT pos 50; item 0 bounds 3 0 40 23\n",
            "   then SB_LINEUP: origin 1: 0,-21, top index 0, SB_HORZ pos 0, SB_VERT pos 29; item 0 bounds 3 21 40 44\n",
            "   WM_HSCROLL SB_LINERIGHT: origin 1: 21,0, top index 0, SB_HORZ pos 21, SB_VERT pos 0; item 0 bounds -18 0 19 23\n",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let (ctx, mut program, _) = program_list(4, 0);
        // Windows' "item N" is 37 wide with its margins, and 43 from
        // "item 10" on (39 of text, all a spacing of 43 leaves it on one
        // line, #975). Here the labels are short, but the last, which
        // is that wide.
        const WIDE: &str = "item 29x";
        let fill = |program: &mut Program, list: u32, from: u32| {
            let font = ListFont::of(&ctx, list);
            assert!(font.line_width(&units("i")) + 4 <= 37 && font.line_width(&units(WIDE)) == 39);
            for index in from..30 {
                insert_item(&ctx, program, list, Some(if index == 29 { WIDE } else { "i" }), index, 0, 0);
            }
        };
        let list = small_list(&ctx, &mut program, LVS_ICON);
        for index in 0..6 {
            insert_item(&ctx, &mut program, list, Some("i"), index, 0, 0);
        }
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)), "6 items");
        insert_item(&ctx, &mut program, list, Some("i"), 6, 0, 0);
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 1), list_bar(&ctx, list, 0)), (user::WS_VSCROLL, (129, 96), (0, 110, 0, 96), (0, 100, 0, 0)), "7 items");
        assert_eq!((lv_rect(&ctx, &mut program, list, 4, 1), lv_rect(&ctx, &mut program, list, 6, 1)), ((56, 43, 72, 47), (13, 86, 29, 90)), "three to a row");
        fill(&mut program, list, 7);
        let both = user::WS_VSCROLL | user::WS_HSCROLL;
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 0), list_bar(&ctx, list, 1)), (both, (129, 79), (0, 130, 0, 129), (0, 411, 0, 79)), "30 items");
        assert_eq!([0, 1, 2].map(|part| lv_rect(&ctx, &mut program, list, 29, part)), [(86, 387, 129, 410), (99, 387, 115, 391), (86, 393, 129, 410)]);
        let pos = |bar: usize| list_bar(&ctx, list, bar).2;
        for (code, to) in [(1, 21), (3, 100), (5 | 200 << 16, 100), (4 | 200 << 16, 100), (7, 333), (1, 333), (0, 312), (2, 233), (6, 0)] {
            listview_proc(&ctx, &mut program, list, 0x0115, code, 0);
            assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (to, (0, to)), "WM_VSCROLL code {code}");
        }
        assert_eq!(lv_rect(&ctx, &mut program, list, 0, 1), (13, 0, 29, 4));
        // Across: a line is 21, and there are 2 to go.
        for (code, to) in [(1, 2), (3, 2), (0, 0), (7, 2), (6, 0)] {
            listview_proc(&ctx, &mut program, list, 0x0114, code, 0);
            assert_eq!((pos(0), lv_origin(&ctx, &mut program, list)), (to, (to, 0)), "WM_HSCROLL code {code}");
        }
        // The thumb dragged: to the bar's track position.
        drag_thumb(&ctx, &mut program, list, true, 178);
        assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (178, (0, 178)));
        // LVM_ENSUREVISIBLE: the last item's bottom on the client's, one
        // above's top on its top; nothing across (#978: wrap897's "pos
        // 2" across was where its bar already was; lv977.c, run
        // 50496805347, from 0: still 0).
        listview_proc(&ctx, &mut program, list, 0x1013, 29, 0);
        assert_eq!((pos(1), pos(0)), (331, 0));
        listview_proc(&ctx, &mut program, list, 0x1013, 13, 0);
        assert_eq!(pos(1), 172);
        listview_proc(&ctx, &mut program, list, 0x1013, 0, 0);
        assert_eq!((pos(1), pos(0)), (0, 0));
        // LVM_SCROLL: pixels. The wheel: 2 lines of a page of 79.
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1014, 0, 40), 1);
        assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (40, (0, 40)));
        listview_proc(&ctx, &mut program, list, 0x1014, 0, -40i32 as u32);
        wheel(&ctx, &mut program, list, -1);
        assert_eq!(pos(1), 42);
        wheel(&ctx, &mut program, list, 1);
        assert_eq!(pos(1), 0);
        // The program's own SetScrollInfo stays, and the view where it
        // was; then each moves by what the bar does, the view out of its
        // items too.
        let program_sets = |program: &mut Program, to: i32| {
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[1].2 = to;
            listview_proc(&ctx, program, list, 0x1004, 0, 0);
        };
        program_sets(&mut program, 50);
        assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (50, (0, 0)), "not put back");
        listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
        assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (71, (0, 21)), "SB_LINEDOWN");
        drag_thumb(&ctx, &mut program, list, true, 0);
        assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (0, (0, -50)), "the thumb dragged to the top");
        assert_eq!(lv_rect(&ctx, &mut program, list, 0, 1), (13, 50, 29, 54), "the items 50 down");
        listview_proc(&ctx, &mut program, list, 0x0115, 7, 0);
        assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (333, (0, 283)));
        listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
        program_sets(&mut program, 50);
        listview_proc(&ctx, &mut program, list, 0x0115, 0, 0);
        assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (29, (0, -50 - 21)), "SB_LINEUP");

        // The icons keep their places when the view's size changes.
        let kept = small_list(&ctx, &mut program, LVS_ICON);
        fill(&mut program, kept, 0);
        assert_eq!(lv_rect(&ctx, &mut program, kept, 29, 0), (86, 387, 129, 410));
        user::set_window_pos(&ctx, &mut program, kept, 0, 10, 10, 300, 100, 0x14);
        assert_eq!((list_bars(&ctx, kept), client_size(&ctx, kept), list_bar(&ctx, kept, 1)), (user::WS_VSCROLL, (279, 96), (0, 411, 0, 96)), "300 x 100");
        assert_eq!(lv_rect(&ctx, &mut program, kept, 29, 0), (86, 387, 129, 410));
        // LVM_ARRANGE: six to a row.
        assert_eq!(listview_proc(&ctx, &mut program, kept, 0x1016, 0, 0), 1);
        assert_eq!((lv_rect(&ctx, &mut program, kept, 29, 0), list_bar(&ctx, kept, 1)), ((215, 172, 258, 195), (0, 196, 0, 96)));
        // LVS_AUTOARRANGE: at once, each time.
        let auto = small_list(&ctx, &mut program, LVS_ICON | LVS_AUTOARRANGE);
        fill(&mut program, auto, 0);
        assert_eq!((lv_rect(&ctx, &mut program, auto, 29, 0), list_bar(&ctx, auto, 0), list_bar(&ctx, auto, 1)), ((86, 387, 129, 410), (0, 130, 0, 129), (0, 411, 0, 79)));
        user::set_window_pos(&ctx, &mut program, auto, 0, 10, 10, 300, 100, 0x14);
        assert_eq!((list_bars(&ctx, auto), client_size(&ctx, auto), list_bar(&ctx, auto, 1)), (user::WS_VSCROLL, (279, 96), (0, 196, 0, 96)));
        assert_eq!([0, 1, 2].map(|part| lv_rect(&ctx, &mut program, auto, 29, part)), [(215, 172, 258, 195), (228, 172, 244, 176), (215, 178, 258, 195)]);
        user::set_window_pos(&ctx, &mut program, auto, 0, 10, 10, 100, 100, 0x14);
        assert_eq!((list_bars(&ctx, auto), client_size(&ctx, auto), list_bar(&ctx, auto, 0), list_bar(&ctx, auto, 1)), (both, (79, 79), (0, 87, 0, 79), (0, 626, 0, 79)));
        assert_eq!([0, 1, 2].map(|part| lv_rect(&ctx, &mut program, auto, 29, part)), [(43, 602, 86, 625), (56, 602, 72, 606), (43, 608, 86, 625)]);

        // LVS_ALIGNLEFT: down, then across.
        let left = small_list(&ctx, &mut program, LVS_ICON | LVS_ALIGNLEFT);
        fill(&mut program, left, 0);
        assert_eq!((list_bars(&ctx, left), client_size(&ctx, left), list_bar(&ctx, left, 0)), (user::WS_HSCROLL, (146, 79), (0, 646, 0, 146)));
        assert_eq!([0, 1, 4, 29].map(|index| lv_rect(&ctx, &mut program, left, index, 1)), [(13, 0, 29, 4), (13, 43, 29, 47), (99, 0, 115, 4), (615, 43, 631, 47)]);
        assert_eq!(lv_rect(&ctx, &mut program, left, 29, 0), (602, 43, 645, 66));
        listview_proc(&ctx, &mut program, left, 0x0114, 1, 0);
        assert_eq!((list_bar(&ctx, left, 0).2, lv_origin(&ctx, &mut program, left), lv_rect(&ctx, &mut program, left, 0, 1)), (21, (21, 0), (-8, 0, 8, 4)), "SB_LINERIGHT");
        listview_proc(&ctx, &mut program, left, 0x1013, 29, 0);
        assert_eq!(list_bar(&ctx, left, 0).2, 645 - 146, "LVM_ENSUREVISIBLE");
        // Down and Right go along a column and to the next.
        let grid = grid_of(&ctx, &mut program, left);
        assert_eq!((grid.key(0x28, Some(0)), grid.key(0x27, Some(0)), grid.key(0x28, Some(1))), (Some(1), Some(2), Some(2)));
    }

    /// LVM_INSERTITEMW of `label` (None: LPSTR_TEXTCALLBACK) at `index`
    /// with an lParam and a state (#712); where it went.
    fn insert_item(ctx: &ApiContext, program: &mut Program, list: u32, label: Option<&str>, index: u32, lparam: u32, state: u32) -> u32 {
        use crate::win32::nt6::testing::wide;
        let text = 0x6_C000 + 0x100 * (index % 16);
        let va = match label {
            Some(label) => {
                program.write_bytes(text, &wide(label)).unwrap();
                text
            }
            None => LPSTR_TEXTCALLBACK,
        };
        let item = 0x5_2000;
        let _ = program.write_bytes(item, &[0; 0x60]);
        let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, LVIF_TEXT | LVIF_PARAM | LVIF_STATE), (1, index), (3, state), (4, state), (5, va), (8, lparam)] {
            view.set(program, field, value);
        }
        listview_proc(ctx, program, list, 0x104D, 0, item)
    }

    /// LVM_SETITEMTEXTW of item `index`'s subitem `sub` (#712).
    fn set_item_text(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, sub: u32, label: Option<&str>) -> u32 {
        use crate::win32::nt6::testing::wide;
        let va = match label {
            Some(label) => {
                program.write_bytes(0x6_D000, &wide(label)).unwrap();
                0x6_D000
            }
            None => LPSTR_TEXTCALLBACK,
        };
        let item = 0x5_2100;
        let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, LVIF_TEXT), (2, sub), (5, va)] {
            view.set(program, field, value);
        }
        listview_proc(ctx, program, list, 0x1074, index, item)
    }

    /// The items' labels and lParams, in their order.
    fn rows(ctx: &ApiContext, list: u32) -> Vec<(String, u32)> {
        with_list(ctx, list, |l| l.items.kept.iter().map(|i| (String::from_utf16_lossy(i.texts.first().map_or(&[][..], |t| &t[..])), i.lparam)).collect())
    }

    fn labels_of(ctx: &ApiContext, list: u32) -> Vec<String> {
        rows(ctx, list).into_iter().map(|r| r.0).collect()
    }

    /// #712: LVS_SORTASCENDING puts each inserted item where lstrcmpW
    /// orders its label (Windows' order: "apple" before "Apple" before
    /// "banana", digits first), whatever iItem says, and answers where;
    /// LVS_SORTDESCENDING the other way. Both layouts.
    #[test]
    fn a_sorted_list_inserts_in_its_labels_order() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING);
            let mut placed = Vec::new();
            for (n, label) in ["pear", "Apple", "banana", "apple", "0", "cherry"].into_iter().enumerate() {
                placed.push(insert_item(&ctx, &mut program, list, Some(label), 0, n as u32, 0));
            }
            assert_eq!(placed, vec![0, 0, 1, 0, 0, 4], "{ptr_size}");
            assert_eq!(labels_of(&ctx, list), ["0", "apple", "Apple", "banana", "cherry", "pear"], "{ptr_size}");
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTDESCENDING);
            for (n, label) in ["pear", "Apple", "banana", "apple", "0", "cherry"].into_iter().enumerate() {
                insert_item(&ctx, &mut program, list, Some(label), n as u32, n as u32, 0);
            }
            assert_eq!(labels_of(&ctx, list), ["pear", "cherry", "banana", "Apple", "apple", "0"], "{ptr_size}");
            // Both: descending.
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING | LVS_SORTDESCENDING);
            for label in ["a", "c", "b"] {
                insert_item(&ctx, &mut program, list, Some(label), 0, 0, 0);
            }
            assert_eq!(labels_of(&ctx, list), ["c", "b", "a"], "{ptr_size}");
        }
    }

    /// #712, Wine's test_sorting (passes on Windows): a list made sorted
    /// after its items "B", "C", "A" keeps their order; "D" goes after
    /// them all (each is below it), "0" first (before "B", the first not
    /// below it). A virtual list and an LVS_OWNERDRAWFIXED one are not
    /// sorted.
    #[test]
    fn a_list_sorted_later_scans_for_the_first_label_not_below() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            for (n, label) in ["B", "C", "A"].into_iter().enumerate() {
                assert_eq!(insert_item(&ctx, &mut program, list, Some(label), n as u32, 0, 0), n as u32);
            }
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style |= LVS_SORTASCENDING;
            assert_eq!(labels_of(&ctx, list), ["B", "C", "A"], "{ptr_size}: not sorted by the style");
            assert_eq!(insert_item(&ctx, &mut program, list, Some("D"), 0, 0, 0), 3, "{ptr_size}");
            assert_eq!(insert_item(&ctx, &mut program, list, Some("0"), 4, 0, 0), 0, "{ptr_size}");
            assert_eq!(labels_of(&ctx, list), ["0", "B", "C", "A", "D"], "{ptr_size}");
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING | LVS_OWNERDRAWFIXED);
            for (n, label) in ["b", "a"].into_iter().enumerate() {
                assert_eq!(insert_item(&ctx, &mut program, list, Some(label), n as u32, 0, 0), n as u32, "{ptr_size}: owner-drawn");
            }
        }
    }

    /// #712: a sorted list takes no label from its parent
    /// (LPSTR_TEXTCALLBACK): LVM_INSERTITEM is -1, LVM_SETITEMTEXT and
    /// LVM_SETITEM of the label FALSE; a subitem's may be. An unsorted list
    /// takes it.
    #[test]
    fn a_sorted_list_refuses_a_callback_label() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
            assert_eq!(insert_item(&ctx, &mut program, list, None, 0, 0, 0), u32::MAX, "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1004, 0, 0), 0);
            assert_eq!(insert_item(&ctx, &mut program, list, Some("x"), 0, 0, 0), 0);
            assert_eq!(set_item_text(&ctx, &mut program, list, 0, 0, None), 0, "{ptr_size}");
            let item = 0x5_2100;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, LVIF_TEXT), (1, 0), (2, 0), (5, LPSTR_TEXTCALLBACK)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104C, 0, item), 0, "{ptr_size}: LVM_SETITEMW");
            assert_eq!(labels_of(&ctx, list), ["x"]);
            assert_eq!(set_item_text(&ctx, &mut program, list, 0, 1, None), 1, "{ptr_size}: a subitem");
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            assert_eq!(insert_item(&ctx, &mut program, list, None, 0, 0, 0), 0, "{ptr_size}: unsorted");
        }
    }

    /// #712: a sorted list kept sorted: an item whose label changes
    /// (LVM_SETITEMTEXT, LVM_SETITEM) moves to where its label sorts, its
    /// selection and focus with it; a subitem's text moves nothing.
    #[test]
    fn a_relabelled_item_moves_with_its_state() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
            for (n, label) in ["a", "b", "c", "d"].into_iter().enumerate() {
                insert_item(&ctx, &mut program, list, Some(label), n as u32, n as u32, if label == "b" { LVIS_SELECTED | LVIS_FOCUSED } else { 0 });
            }
            assert_eq!(set_item_text(&ctx, &mut program, list, 1, 0, Some("z")), 1);
            assert_eq!(labels_of(&ctx, list), ["a", "c", "d", "z"], "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 2), 3, "{ptr_size}: the selection followed");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 3, "{ptr_size}: the focus followed");
            assert_eq!(set_item_text(&ctx, &mut program, list, 0, 1, Some("zzz")), 1);
            assert_eq!(labels_of(&ctx, list), ["a", "c", "d", "z"], "{ptr_size}: a subitem");
            // LVM_SETITEMW of the label: "0" first.
            program.write_bytes(0x6_D100, &crate::win32::nt6::testing::wide("0")).unwrap();
            let item = 0x5_2100;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, LVIF_TEXT), (1, 3), (2, 0), (5, 0x6_D100)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104C, 0, item), 1);
            assert_eq!(rows(&ctx, list), [("0".to_string(), 1), ("a".to_string(), 0), ("c".to_string(), 2), ("d".to_string(), 3)], "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 2), 0, "{ptr_size}");
            // Unsorted: the label changes in place.
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b"]);
            set_item_text(&ctx, &mut program, list, 0, 0, Some("z"));
            assert_eq!(labels_of(&ctx, list), ["z", "b"], "{ptr_size}");
        }
    }

    /// #712: LVM_SORTITEMS calls the program's function with the items'
    /// lParams and lParamSort, and orders them by its answers, stably
    /// (equal ones keep their order); the selection and focus go with
    /// their items. Both layouts.
    #[test]
    fn sortitems_orders_by_the_programs_function_on_lparams() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            for (n, (label, lparam)) in [("w", 30), ("x", 10), ("y", 20), ("z", 10)].into_iter().enumerate() {
                insert_item(&ctx, &mut program, list, Some(label), n as u32, lparam, if label == "y" { LVIS_SELECTED | LVIS_FOCUSED } else { 0 });
            }
            program.take();
            program.compare = Some(|a, b, _| a as i32 - b as i32);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0x77, COMPARE_PROC), 1, "{ptr_size}");
            assert_eq!(labels_of(&ctx, list), ["x", "z", "y", "w"], "{ptr_size}");
            assert!(!program.compares.is_empty());
            assert!(program.compares.iter().all(|&(a, b, sort)| [10, 20, 30].contains(&a) && [10, 20, 30].contains(&b) && sort == 0x77), "{ptr_size}: {:?}", program.compares);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 2), 2, "{ptr_size}: selected");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 2, "{ptr_size}: focused");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 1);
            assert!(program.take().is_empty(), "no notifications");
            // Descending, by the same function turned round.
            program.compare = Some(|a, b, _| b as i32 - a as i32);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 1);
            assert_eq!(labels_of(&ctx, list), ["w", "y", "x", "z"], "{ptr_size}");
        }
    }

    /// #712: LVM_SORTITEMSEX gives the program the items' indexes as they
    /// were before the sort (the items stay there until it ends, so the
    /// program may read them by those), not their lParams.
    #[test]
    fn sortitemsex_gives_the_function_indexes() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["d", "b", "a", "c"]);
            // By the label's index into "dbac": index 0 is "d", ...
            program.compare = Some(|a, b, _| {
                let key = |i: u32| b"dbac"[i as usize] as i32;
                key(a) - key(b)
            });
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1051, 5, COMPARE_PROC), 1, "{ptr_size}");
            assert_eq!(labels_of(&ctx, list), ["a", "b", "c", "d"], "{ptr_size}");
            assert!(program.compares.iter().all(|&(a, b, sort)| a < 4 && b < 4 && a != b && sort == 5), "{ptr_size}: {:?}", program.compares);
        }
    }

    /// #712: a sort survives the program's function: one that answers
    /// "after" whatever it is asked ends after a bounded number of calls
    /// with every item once; one whose call fails leaves the order and is
    /// FALSE. No function, a virtual list and a sort during a sort are
    /// FALSE; one item is sorted without a call.
    #[test]
    fn a_sort_survives_the_programs_function() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            let labels: Vec<String> = (0..50).map(|i| format!("{i:02}")).collect();
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            fill(&ctx, &mut program, list, &[("Name", 100)], &refs);
            program.compare = Some(|_, _, _| 1);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 1);
            assert!(program.compares.len() <= 50 * 6, "{ptr_size}: {} calls", program.compares.len());
            let mut after = labels_of(&ctx, list);
            after.sort();
            assert_eq!(after, labels, "{ptr_size}: each item once");
            let before = labels_of(&ctx, list);
            program.compares.clear();
            program.compare = Some(|a, b, _| a as i32 - b as i32);
            program.compare_fails_at = 3;
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 0, "{ptr_size}: a call failed");
            assert_eq!(labels_of(&ctx, list), before, "{ptr_size}: kept");
            program.compare_fails_at = usize::MAX;
            assert!(!with_list(&ctx, list, |l| l.sorting), "the sort ended");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, 0), 0, "{ptr_size}: no function");
            with_list(&ctx, list, |l| l.sorting = true);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 0, "{ptr_size}: during a sort");
            with_list(&ctx, list, |l| l.sorting = false);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 1);
            assert_eq!(labels_of(&ctx, list), labels, "{ptr_size}: sorted again");
            // One item: TRUE, nothing asked.
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["one"]);
            program.compare = Some(|_, _, _| panic!("not asked"));
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 1);
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_OWNERDATA);
            listview_proc(&ctx, &mut program, list, 0x102F, 10, 0);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 0, "{ptr_size}: virtual");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1051, 0, COMPARE_PROC), 0, "{ptr_size}: virtual");
        }
    }

    /// #725: LVM_INSERTITEM's index, as Wine's LISTVIEW_InsertItemT and
    /// its tests: a negative iItem fails (-1) in an unsorted list and
    /// changes nothing; in a sorted one the label decides; past the end
    /// is the end; a subitem (iSubItem 1, Wine's test_create, Windows'
    /// too) and no LVITEM fail; a virtual list takes any index, last.
    #[test]
    fn insertitem_refuses_a_negative_index_in_an_unsorted_list() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b"]);
            for index in [u32::MAX, -5i32 as u32, i32::MIN as u32] {
                assert_eq!(insert_item(&ctx, &mut program, list, Some("neg"), index, 0, 0), u32::MAX, "{ptr_size}: {index}");
            }
            assert_eq!(labels_of(&ctx, list), ["a", "b"], "{ptr_size}: nothing added");
            assert_eq!(insert_item(&ctx, &mut program, list, Some("far"), 100, 0, 0), 2, "{ptr_size}: past the end, last");
            assert_eq!(insert_item(&ctx, &mut program, list, Some("mid"), 1, 0, 0), 1);
            assert_eq!(labels_of(&ctx, list), ["a", "mid", "b", "far"], "{ptr_size}");
            // iSubItem 1: -1.
            let item = 0x5_2000;
            crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item).set(&mut program, 2, 1);
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, item), u32::MAX, "{ptr_size}: a subitem");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, 0), u32::MAX, "{ptr_size}: no LVITEM");
            assert_eq!(labels_of(&ctx, list).len(), 4);
            // Sorted: the label places it, iItem -1 included.
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING);
            fill(&ctx, &mut program, list, &[("Name", 100)], &[]);
            assert_eq!(insert_item(&ctx, &mut program, list, Some("m"), u32::MAX, 0, 0), 0, "{ptr_size}");
            assert_eq!(insert_item(&ctx, &mut program, list, Some("a"), u32::MAX, 0, 0), 0, "{ptr_size}");
            assert_eq!(insert_item(&ctx, &mut program, list, Some("z"), -7i32 as u32, 0, 0), 2, "{ptr_size}");
            assert_eq!(labels_of(&ctx, list), ["a", "m", "z"], "{ptr_size}");
            // Virtual: any index, counted last.
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_OWNERDATA);
            listview_proc(&ctx, &mut program, list, 0x102F, 3, 0);
            assert_eq!(insert_item(&ctx, &mut program, list, Some("v"), u32::MAX, 0, 0), 3, "{ptr_size}: virtual");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1004, 0, 0), 4);
        }
        assert!(insert_index_valid(false, false, 0x1000, 0, 0));
        assert!(!insert_index_valid(false, false, 0x1000, -1, 0));
        assert!(insert_index_valid(false, true, 0x1000, -1, 0));
        assert!(!insert_index_valid(false, true, 0x1000, -1, 2));
        assert!(insert_index_valid(true, false, 0, -1, 1));
    }

    /// #712: rows that move take along the label being edited and the
    /// item clicked again; a row's place after one moved.
    #[test]
    fn edits_follow_moved_rows() {
        assert_eq!((0..5).map(|i| moved(i, 1, 3)).collect::<Vec<_>>(), [0, 3, 1, 2, 4]);
        assert_eq!((0..5).map(|i| moved(i, 3, 1)).collect::<Vec<_>>(), [0, 2, 3, 1, 4]);
        assert_eq!((0..3).map(|i| moved(i, 1, 1)).collect::<Vec<_>>(), [0, 1, 2]);
        let mut list = ListView { edit: Some(LabelEdit { hwnd: 9, item: 2, ending: false }), slow_click: Some((0, true)), ..ListView::default() };
        list.remap(|i| 3 - i);
        assert_eq!((list.edit.unwrap().item, list.slow_click.unwrap().0), (1, 3));
    }

    /// #712: a program sorting on LVN_COLUMNCLICK marks the column with
    /// HDF_SORTUP or HDF_SORTDOWN (HDM_SETITEM): the header draws the
    /// arrow beside the title, its point up (rows widening downwards) or
    /// down.
    #[test]
    fn the_header_draws_the_sort_arrow_its_way() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            for (fmt, up) in [(HDF_SORTUP, true), (HDF_SORTDOWN, false)] {
                let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
                fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
                let header = header_of(&ctx, list);
                let item = 0x7_1000;
                let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
                for (field, value) in [(0, HDI_FORMAT), (5, HDF_STRING | fmt)] {
                    hditem.set(&mut program, field, value);
                }
                assert_eq!(send(&ctx, &mut program, header, 0x120C, 0, item), 1, "HDM_SETITEMW");
                header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
                let h = ListFont::of(&ctx, list).header_height();
                let font = ListFont::of(&ctx, list);
                let arrow = title_layout(crate::win32::gfx::Rect::new(0, 0, 100, h), fmt, font.width(&"Name".encode_utf16().collect::<Vec<_>>()), None, 6).2.expect("an arrow");
                let shadow = crate::win32::gdi::sys_color(16);
                let middle = arrow.top + arrow.height() / 2;
                // Its four rows about the middle (the header's edges above and below).
                let widths: Vec<usize> = (middle - 3..middle + 3).map(|y| (arrow.left..arrow.right).filter(|&x| list_pixel(&ctx, header, x, y) == shadow).count()).filter(|&n| n > 0).collect();
                assert_eq!(widths.len(), 4, "{ptr_size} {fmt:x}: {widths:?}");
                let widening = widths.windows(2).all(|w| w[0] < w[1]);
                let narrowing = widths.windows(2).all(|w| w[0] > w[1]);
                assert!(if up { widening } else { narrowing }, "{ptr_size} {fmt:x}: {widths:?}");
                // The list's column 1 has none.
                assert_eq!(with_header(&ctx, header, |hd| hd.items[1].fmt) & (HDF_SORTUP | HDF_SORTDOWN), 0);
            }
        }
    }

    /// #717: a W program's names past the code page ("Żółw ąę 😀 漢字",
    /// WinForms' ListView and ColumnHeader) come back whole from the W
    /// messages (LVM_GETITEMTEXTW, LVM_GETCOLUMNW, the header's
    /// HDM_GETITEMW) and in the code page's form from the A ones; a
    /// label is as wide as GetTextExtentPoint32W measures it
    /// (LVM_GETSTRINGWIDTHW) and is drawn with its own glyphs, not the
    /// code page's '?'. Both layouts, the bitmap face and a TrueType font.
    #[test]
    fn a_lists_names_and_titles_past_the_code_page_come_back_whole_and_are_drawn() {
        use crate::win32::nt6::testing::wide;
        let (name, title) = ("Żółw ąę 😀 漢字.txt", "Zażółć 😀 漢字");
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[(title, 150), ("Size", 60)], &[name]);
            let (item, buffer) = (0x7_0000, 0x7_1000);
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(2, 0), (5, buffer), (6, 64)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1073, 0, item), units(name).len() as u32, "{ptr_size}: LVM_GETITEMTEXTW");
            assert_eq!(unicode::read_wstr(&mut program, buffer), units(name));
            let ansi = unicode::wide_to_ansi(&units(name));
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x102D, 0, item), ansi.len() as u32, "LVM_GETITEMTEXTA");
            assert_eq!(crate::win32::read_cstr(&mut program, buffer), ansi);
            // The column's title, and the header's.
            let column = 0x7_2000;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
            for (field, value) in [(0, 4), (3, buffer), (4, 64)] {
                view.set(&mut program, field, value);
            }
            listview_proc(&ctx, &mut program, list, 0x105F, 0, column);
            assert_eq!(unicode::read_wstr(&mut program, buffer), units(title), "{ptr_size}: LVM_GETCOLUMNW");
            listview_proc(&ctx, &mut program, list, 0x1019, 0, column);
            assert_eq!(crate::win32::read_cstr(&mut program, buffer), unicode::wide_to_ansi(&units(title)), "LVM_GETCOLUMNA");
            let header = header_of(&ctx, list);
            // HDITEM: mask, cxy, pszText, hbm, cchTextMax.
            let hd = 0x7_3000;
            let (text_at, cch_at) = if ptr_size == 8 { (8, 24) } else { (8, 16) };
            for (offset, value) in [(0, 2), (text_at, buffer), (cch_at, 64)] {
                let _ = program.write_u32(hd + offset, value);
            }
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x120B, 0, hd);
            assert_eq!(unicode::read_wstr(&mut program, buffer), units(title), "{ptr_size}: HDM_GETITEMW");
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x1203, 0, hd);
            assert_eq!(crate::win32::read_cstr(&mut program, buffer), unicode::wide_to_ansi(&units(title)), "HDM_GETITEMA");
            // Measured as drawn.
            program.write_bytes(0x7_4000, &wide(name)).unwrap();
            let measured = listview_proc(&ctx, &mut program, list, 0x1057, 0, 0x7_4000) as i32;
            assert_eq!(measured, ListFont::of(&ctx, list).width(&units(name)), "LVM_GETSTRINGWIDTHW");
            // Drawn with its glyphs (the bitmap face, what it lacks
            // linked): unlike the code page's '?'s.
            let Some((dejavu, truetype)) = dejavu(&ctx) else { return };
            {
                let font = 0;
                let (h, r) = (ListFont::of(&ctx, list).header_height(), row_height(&ctx, list));
                let shot = |ctx: &ApiContext, program: &mut Program| {
                    listview_proc(ctx, program, list, 0x000F, 0, 0);
                    (0..r).flat_map(|y| (0..150).map(move |x| (x, h + y))).map(|(x, y)| list_pixel(ctx, list, x, y)).collect::<Vec<u32>>()
                };
                let whole = shot(&ctx, &mut program);
                with_list(&ctx, list, |l| l.items.kept_mut(0).unwrap().set_text(0, Some(unicode::ansi_to_wide(&ansi))));
                let code_page = shot(&ctx, &mut program);
                with_list(&ctx, list, |l| l.items.kept_mut(0).unwrap().set_text(0, Some(units(name))));
                assert_ne!(whole, code_page, "{ptr_size}, font {font:#x}: the label drawn whole");
                assert!(whole.iter().filter(|&&p| p & 0xFF < 0x80).count() > 20, "it has ink");
            }
            // In a TrueType font: measured with the fonts linked to it,
            // its own advances where it has the characters.
            ctx.shared.borrow_mut().gui.window_mut(list).unwrap().font = dejavu;
            let measured = listview_proc(&ctx, &mut program, list, 0x1057, 0, 0x7_4000) as i32;
            assert_eq!(measured, crate::win32::ttfont::font_text_width(&ctx, dejavu, &units(name)), "{ptr_size}: in DejaVu Sans");
            let polish = units("Zażółć");
            assert_eq!(ListFont::of(&ctx, list).width(&polish), polish.iter().map(|&u| truetype.char_advance(u32::from(u))).sum::<i32>());
        }
    }

    /// #717: a property sheet's caption from a W program is the frame's
    /// title whole (the dialog template's UTF-16 title), and PSM_SETTITLEW
    /// keeps it so.
    #[test]
    fn a_property_sheets_frame_title_keeps_w_text() {
        let caption = "Właściwości 漢字";
        let units = units(caption);
        let frame = DialogTemplate { style: 0x80C8_0000, ex_style: 0, x: 0, y: 0, cx: 100, cy: 50, class: None, title: unicode::wide_to_ansi(&units), title_wide: units.clone(), font: None, items: Vec::new() };
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let block = frame_template(&ctx, &mut memory, &frame);
        let parsed = controls::parse_template(&mut memory, block).expect("the frame's template");
        assert_eq!(parsed.title_wide, units, "the frame's template title whole");
        // PSM_SETTITLEW: the frame's title as given.
        let hwnd = 0x500;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, ..Default::default() });
        unicode::write_wide(&mut memory, 0x2_9000, &units, true);
        sheet_proc(&ctx, &mut memory, hwnd, 0x478, 0, 0x2_9000);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().title, caption);
    }

    /// #732: a page's tab title: PSP_USETITLE's pszTitle (a W program's
    /// whole, an A one's through the code page), else its template's
    /// caption, UTF-16 as the template holds it; no title without either.
    #[test]
    fn a_pages_tab_title_comes_from_psz_title_or_its_templates_caption() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let polish = units("Ogólne 漢字 😀");
        unicode::write_wide(&mut memory, 0x2_0000, &polish, true);
        assert_eq!(page_title(&ctx, &mut memory, PSP_USETITLE, 0, 0x2_0000, None, true), polish);
        let _ = memory.write_bytes(0x2_1000, b"Caf\xE9\0");
        assert_eq!(page_title(&ctx, &mut memory, PSP_USETITLE, 0, 0x2_1000, None, false), unicode::ansi_to_wide(b"Caf\xE9"));
        let caption = units("Zaawansowane ✓");
        let template = DialogTemplate { style: 0, ex_style: 0, x: 0, y: 0, cx: 10, cy: 10, class: None, title: unicode::wide_to_ansi(&caption), title_wide: caption.clone(), font: None, items: Vec::new() };
        assert_eq!(page_title(&ctx, &mut memory, 0, 0, 0x2_0000, Some(&template), true), caption, "the caption without PSP_USETITLE");
        let plain = DialogTemplate { title: b"General".to_vec(), title_wide: Vec::new(), ..template.clone() };
        assert_eq!(page_title(&ctx, &mut memory, 0, 0, 0, Some(&plain), false), units("General"));
        assert_eq!(page_title(&ctx, &mut memory, PSP_USETITLE, 0, 0, Some(&plain), false), Vec::<u16>::new(), "PSP_USETITLE without a title");
    }

    /// A property sheet frame (0x500, 400 x 300 at (100, 100)) with its
    /// tab control at (10, 10) and OK, Cancel, Apply (disabled) below,
    /// pages titled A, B, C whose windows exist (0x601...), laid out.
    fn sheet_with_tabs(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        sheet_with_tab_icons(ctx, memory, [None, None, None])
    }

    /// `sheet_with_tabs` whose pages have `icons`.
    fn sheet_with_tab_icons(ctx: &ApiContext, memory: &mut Sparse, icons: [Option<crate::win32::icon::IconImage>; 3]) -> u32 {
        let sheet = 0x500;
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = |hwnd: u32, parent: u32, class: &str, id: u32, (x, y, w, h): (i32, i32, i32, i32)| crate::win32::GuestWindow { hwnd, parent, class: class.into(), id, x, y, width: w, height: h, style: if parent != 0 { 0x4000_0000 } else { 0 }, visible: true, extra: vec![0; 32], ..Default::default() };
            shared.gui.windows.push(window(sheet, 0, "#32770", 0, (100, 100, 400, 300)));
            shared.gui.windows.push(window(0x510, sheet, "SysTabControl32", ID_TABS, (10, 10, 300, 200)));
            for (n, id) in [IDOK, IDCANCEL, ID_APPLY].into_iter().enumerate() {
                shared.gui.windows.push(window(0x520 + n as u32, sheet, "Button", id, (100 + 60 * n as i32, 220, 50, 20)));
            }
            shared.gui.window_mut(0x522).unwrap().disabled = true;
            for n in 0..3 {
                let mut page = window(0x601 + n, sheet, "#32770", 0, (0, 0, 280, 180));
                page.visible = false;
                shared.gui.windows.push(page);
            }
        }
        let pages = ["A", "B", "C"].iter().enumerate().map(|(n, t)| Page { handle: 0x7000 + n as u32, psp: 0, title: units(t), icon: icons[n].clone(), template: 0, dlg_proc: 0, resource_id: 0, hwnd: 0x601 + n as u32 }).collect();
        let state = Sheet { wizard: false, wide: true, instance: 0, pages, current: usize::MAX, page_x: 7, page_y: 7, page_at: (0, 0), tabs: 0, changed: Vec::new(), images: 0 };
        ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.insert(sheet, state);
        lay_out_tabs(ctx, memory, sheet, (140, 100));
        sheet
    }

    fn sheet_state(ctx: &ApiContext, sheet: u32) -> Sheet {
        ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&sheet).cloned().unwrap()
    }

    /// #732: the sheet's tab control holds a tab a page, titled by it;
    /// it is as large as the largest page (140 x 100 dialog units, in
    /// the system font's base units here) and its tabs and borders
    /// (TCM_ADJUSTRECT), the pages go in its display area, the buttons
    /// move below it (those right of its left edge with its right edge)
    /// and the frame grows by as much.
    #[test]
    fn a_sheets_tab_control_holds_a_tab_a_page_and_the_frame_grows_round_it() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let sheet = sheet_with_tabs(&ctx, &mut memory);
        assert_eq!(crate::win32::tabs::tab_texts(&ctx, 0x510), vec![units("A"), units("B"), units("C")]);
        let (left, top, right, bottom) = crate::win32::tabs::frame_insets(&ctx, 0x510);
        let (page_w, page_h) = controls::map_dialog_units(140, 100, controls::dialog_base_units(&ctx.shared.borrow(), sheet));
        let shared = ctx.shared.borrow();
        let tab = shared.gui.window(0x510).unwrap();
        assert_eq!((tab.x, tab.y, tab.width, tab.height), (10, 10, page_w + left + right, page_h + top + bottom));
        let (grow_x, grow_y) = (left + right, top + bottom);
        let ok = shared.gui.window(0x520).unwrap();
        assert_eq!((ok.x, ok.y), (100 + grow_x, 220 + grow_y), "OK moved below the tabs");
        let frame = shared.gui.window(sheet).unwrap();
        assert_eq!((frame.width, frame.height), (400 + grow_x, 300 + grow_y));
        drop(shared);
        let state = sheet_state(&ctx, sheet);
        assert_eq!((state.page_at, state.tabs), ((10 + left, 10 + top), 0x510));
    }

    /// #766: a page's PSP_USEHICON icon is its tab's, made small
    /// (SM_CXSMICON); PSP_USEICONID's comes from the page's module (none
    /// here); without either, none.
    #[test]
    fn a_pages_icon_is_its_hicon_or_its_icon_resource() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let large = crate::win32::icon::IconImage { width: 32, height: 32, pixels: vec![Some(0xFF0000); 32 * 32] };
        ctx.shared.borrow_mut().gui.icons.insert(0x50_0007, crate::win32::icon::Icon { large: large.clone(), small: large });
        let icon = page_icon(&ctx, &mut memory, PSP_USEHICON, 0, 0x50_0007, true).expect("PSP_USEHICON");
        assert_eq!((icon.width, icon.height), (16, 16));
        assert_eq!(page_icon(&ctx, &mut memory, 0, 0, 0x50_0007, true), None, "no flag: no icon");
        assert_eq!(page_icon(&ctx, &mut memory, PSP_USEHICON, 0, 0x50_0008, true), None, "no such icon");
        assert_eq!(page_icon(&ctx, &mut memory, PSP_USEICONID, 0, 101, true), None, "no such resource");
    }

    /// #766: the sheet gives its tab control an image list of the pages'
    /// small icons, in page order, and each such page's tab its image
    /// (the others none, as Wine's PROPSHEET_CreateTabControl); a tab
    /// with an image is wider by the image and a padding and draws it
    /// left of its title. PSM_ADDPAGE and PSM_REMOVEPAGE keep them in
    /// step; a sheet whose pages have none has no image list.
    #[test]
    fn a_sheets_tabs_show_their_pages_icons() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        sheet_with_tabs(&ctx, &mut memory);
        assert_eq!(crate::win32::tabs::tab_images(&ctx, 0x510), (0, vec![-1, -1, -1]), "no icons: no image list");
        // (No least width, 54 here (#968), for the one-letter titles to
        // show the image's.)
        tab_proc(&ctx, &mut memory, 0x510, 0x1331, 0, 0);
        let plain = crate::win32::tabs::tab_rects(&ctx, 0x510);

        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let icon = |colour: u32| Some(crate::win32::icon::IconImage { width: 16, height: 16, pixels: vec![Some(colour); 256] });
        let sheet = sheet_with_tab_icons(&ctx, &mut memory, [None, icon(0xFF0000), icon(0x0000FF)]);
        let (list, images) = crate::win32::tabs::tab_images(&ctx, 0x510);
        assert_ne!(list, 0);
        assert_eq!(images, vec![-1, 0, 1]);
        assert_eq!(sheet_state(&ctx, sheet).images, list);
        assert_eq!(tab_proc(&ctx, &mut memory, 0x510, 0x1302, 0, 0), list, "TCM_GETIMAGELIST");
        let kept = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map(|l| (l.width, l.height, l.images.len()));
        assert_eq!(kept, Some((16, 16, 2)));
        tab_proc(&ctx, &mut memory, 0x510, 0x1331, 0, 0);
        let rects = crate::win32::tabs::tab_rects(&ctx, 0x510);
        assert_eq!(rects[0].width(), plain[0].width(), "A has no image");
        assert_eq!(rects[1].width(), plain[1].width() + 16 + 6, "B: its image and a padding");
        // Drawn: B's red icon a padding into its tab, in the middle of its height.
        tab_proc(&ctx, &mut memory, 0x510, 0x000F, 0, 0);
        let pixel = |x: i32, y: i32| {
            let mut shared = ctx.shared.borrow_mut();
            let (ox, oy) = user::with_painter(&mut shared, 0x510, true, |p| (p.ox, p.oy)).unwrap();
            shared.gdi.surfaces.get(&sheet).and_then(|s| s.get(x + ox, y + oy)).unwrap()
        };
        let b = rects[1];
        let top = b.top + (b.height() - 16) / 2;
        assert_eq!(pixel(b.left + 6 + 8, top + 8), 0xFF0000, "B's icon");
        assert_eq!(pixel(rects[2].left + 6 + 8, top + 8), 0x0000FF, "C's icon");
        assert_ne!(pixel(rects[0].left + 6 + 8, top + 8), 0xFF0000);
        // PSM_REMOVEPAGE of B: C's image is the first.
        sheet_proc(&ctx, &mut memory, sheet, 0x466, 1, 0);
        assert_eq!(crate::win32::tabs::tab_images(&ctx, 0x510), (list, vec![-1, 0]));
        let kept = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map(|l| l.images[0].pixels[0]);
        assert_eq!(kept, Some(Some(0x0000FF)));
    }

    /// #732: PSM_SETCURSEL shows a page and selects its tab; a tab
    /// clicked (TCN_SELCHANGE) shows its page; PSM_ADDPAGE adds a page
    /// with its tab (its PSP_USETITLE title whole), PSM_REMOVEPAGE takes
    /// one out by handle or index, the current one replaced by its
    /// neighbour. PSM_CHANGED enables Apply until PSM_UNCHANGED.
    #[test]
    fn a_sheets_tabs_follow_its_pages() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let sheet = sheet_with_tabs(&ctx, &mut memory);
        let current = |ctx: &ApiContext| (sheet_state(ctx, sheet).current, crate::win32::tabs::current_tab(ctx, 0x510));
        sheet_proc(&ctx, &mut memory, sheet, 0x465, 1, 0); // PSM_SETCURSEL
        assert_eq!(current(&ctx), (1, 1));
        assert!(ctx.shared.borrow().gui.window(0x602).unwrap().visible, "B shown");
        sheet_proc(&ctx, &mut memory, sheet, 0x465, 0, 0x7002); // by its handle
        assert_eq!(current(&ctx), (2, 2));
        assert!(!ctx.shared.borrow().gui.window(0x602).unwrap().visible, "B hidden again");
        // A tab clicked: the tab control selected it, then TCN_SELCHANGE.
        crate::win32::tabs::select_tab(&ctx, 0x510, 0);
        let nmhdr = 0x3_0000;
        let view = crate::win32::x64::View::new(&memory, &crate::win32::x64::NMHDR, nmhdr);
        for (field, value) in [(0, 0x510), (1, ID_TABS), (2, TCN_SELCHANGING)] {
            view.set(&mut memory, field, value);
        }
        assert_eq!(sheet_proc(&ctx, &mut memory, sheet, WM_NOTIFY, ID_TABS, nmhdr), 1);
        assert_eq!(controls::msg_result(&ctx, sheet), 0, "the page lets go");
        view.set(&mut memory, 2, TCN_SELCHANGE);
        sheet_proc(&ctx, &mut memory, sheet, WM_NOTIFY, ID_TABS, nmhdr);
        assert_eq!(current(&ctx), (0, 0));
        // PSM_ADDPAGE: a PROPSHEETPAGEW (PSP_DLGINDIRECT | PSP_USETITLE).
        let title = units("Właściwości 漢字");
        unicode::write_wide(&mut memory, 0x4_1000, &title, true);
        let template = 0x4_2000;
        for (at, value) in [(0u32, 0x4000_0000u32), (4, 0)] {
            let _ = memory.write_u32(template + at, value);
        }
        let _ = memory.write_bytes(template + 8, &[0; 14]);
        let psp = 0x4_0000;
        for (at, value) in [(0u32, 40u32), (4, PSP_DLGINDIRECT | PSP_USETITLE), (12, template), (20, 0x4_1000)] {
            let _ = memory.write_u32(psp + at, value);
        }
        ctx.shared.borrow_mut().gui.unicode_pages.insert(psp);
        assert_eq!(sheet_proc(&ctx, &mut memory, sheet, 0x467, 0, psp), 1, "PSM_ADDPAGE");
        assert_eq!(controls::msg_result(&ctx, sheet), 1);
        assert_eq!(crate::win32::tabs::tab_texts(&ctx, 0x510), vec![units("A"), units("B"), units("C"), title.clone()]);
        // PSM_REMOVEPAGE: the added one by its handle, A by its index.
        sheet_proc(&ctx, &mut memory, sheet, 0x466, 0, psp);
        assert_eq!(crate::win32::tabs::tab_texts(&ctx, 0x510).len(), 3);
        sheet_proc(&ctx, &mut memory, sheet, 0x465, 2, 0);
        sheet_proc(&ctx, &mut memory, sheet, 0x466, 0, 0);
        assert_eq!(crate::win32::tabs::tab_texts(&ctx, 0x510), vec![units("B"), units("C")]);
        assert_eq!(current(&ctx), (1, 1), "C still shown");
        assert!(ctx.shared.borrow().gui.window(0x601).is_none(), "A's window destroyed");
        // The current one (the last): the one before it shown.
        sheet_proc(&ctx, &mut memory, sheet, 0x466, 1, 0);
        assert_eq!(crate::win32::tabs::tab_texts(&ctx, 0x510), vec![units("B")]);
        assert_eq!(current(&ctx), (0, 0));
        assert!(ctx.shared.borrow().gui.window(0x602).unwrap().visible);
        // Apply.
        let apply = |ctx: &ApiContext| !ctx.shared.borrow().gui.window(0x522).unwrap().disabled;
        assert!(!apply(&ctx), "disabled at first");
        sheet_proc(&ctx, &mut memory, sheet, 0x468, 0x602, 0); // PSM_CHANGED
        assert!(apply(&ctx));
        sheet_proc(&ctx, &mut memory, sheet, 0x46D, 0x602, 0); // PSM_UNCHANGED
        assert!(!apply(&ctx));
    }

    /// #732: the tab control reports the page being activated as the
    /// current one (MFC's GetActiveIndex is its TCM_GETCURSEL: IrfanView's
    /// setup, an MFC wizard, looks its pages up by it from PSN_SETACTIVE)
    /// and goes back to the page shown when the new one cannot be made.
    #[test]
    fn a_sheets_tab_control_reports_the_page_being_activated() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let sheet = sheet_with_tabs(&ctx, &mut memory);
        sheet_proc(&ctx, &mut memory, sheet, 0x465, 1, 0);
        assert_eq!(crate::win32::tabs::tab_proc(&ctx, &mut memory, 0x510, 0x130B, 0, 0), 1, "TCM_GETCURSEL");
        // C's window not made yet, and no template to make it from.
        ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.get_mut(&sheet).unwrap().pages[2].hwnd = 0;
        activate(&ctx, &mut memory, sheet, 2, true);
        assert_eq!((sheet_state(&ctx, sheet).current, crate::win32::tabs::current_tab(&ctx, 0x510)), (1, 1), "back on B");
    }

    /// #732: PSM_SETTITLE with PSH_PROPTITLE puts "Properties for "
    /// before the title.
    #[test]
    fn psm_settitle_with_proptitle_says_properties_for() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let hwnd = 0x500;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, ..Default::default() });
        unicode::write_wide(&mut memory, 0x2_9000, &units("Plik 漢字"), true);
        sheet_proc(&ctx, &mut memory, hwnd, 0x478, PSH_PROPTITLE, 0x2_9000);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().title, "Properties for Plik 漢字");
    }

    /// #717: a tree's items named past the code page (WinForms'
    /// TreeView: TVM_INSERTITEMW) come back whole from TVM_GETITEMW, in
    /// the code page's form from TVM_GETITEMA; the label's rectangle
    /// (TVM_GETITEMRECT) is as wide as it measures, and it is drawn with
    /// its own glyphs (measured before painting: linking fonts reads the
    /// state the painter holds). Both layouts.
    #[test]
    fn a_trees_names_past_the_code_page_come_back_whole_and_are_drawn() {
        use crate::win32::{nt6::testing::wide, treeview::treeview_proc};
        let name = "Żółw ąę 😀 漢字.txt";
        for ptr_size in [4u32, 8] {
            let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
            let params = user::CreateParams { class: "SysTreeView32".into(), style: 0x5000_0000, parent: PARENT, y: 210, width: 300, height: 80, ..Default::default() };
            let tree = user::create_window(&ctx, &mut program, params);
            assert_ne!(tree, 0);
            let put_ptr = |program: &mut Program, va: u32, value: u32| {
                if ptr_size == 8 {
                    let _ = program.write_u64(va, value as i32 as i64 as u64);
                } else {
                    let _ = program.write_u32(va, value);
                }
            };
            // TVINSERTSTRUCTW: TVI_ROOT, TVI_LAST, a TVITEMW with TVIF_TEXT.
            let (insert, text) = (0x7_0000, 0x7_1000);
            program.write_bytes(text, &wide(name)).unwrap();
            put_ptr(&mut program, insert, 0xFFFF_0000);
            put_ptr(&mut program, insert + ptr_size, 0xFFFF_0002);
            let item_va = insert + 2 * ptr_size;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::TVITEM, item_va);
            view.set(&mut program, 0, 1);
            view.set(&mut program, 4, text);
            let item = treeview_proc(&ctx, &mut program, tree, 0x1132, 0, insert);
            assert_ne!(item, 0, "{ptr_size}");
            // TVM_GETITEMW and A: TVIF_TEXT | TVIF_HANDLE.
            let (get, buffer) = (0x7_2000, 0x7_3000);
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::TVITEM, get);
            for (field, value) in [(0, 0x11), (1, item), (4, buffer), (5, 64)] {
                view.set(&mut program, field, value);
            }
            treeview_proc(&ctx, &mut program, tree, 0x113E, 0, get);
            assert_eq!(unicode::read_wstr(&mut program, buffer), units(name), "{ptr_size}: TVM_GETITEMW");
            treeview_proc(&ctx, &mut program, tree, 0x110C, 0, get);
            let ansi = unicode::wide_to_ansi(&units(name));
            assert_eq!(crate::win32::read_cstr(&mut program, buffer), ansi, "TVM_GETITEMA");
            // TVM_GETITEMRECT (text only): the label's width and 4.
            let rect = 0x7_4000;
            put_ptr(&mut program, rect, item);
            assert_eq!(treeview_proc(&ctx, &mut program, tree, 0x1104, 1, rect), 1);
            let (left, right) = (program.read_u32(rect).unwrap() as i32, program.read_u32(rect + 8).unwrap() as i32);
            assert_eq!(right - left, ListFont::of(&ctx, tree).width(&units(name)) + 4);
            // Drawn whole: unlike the code page's form.
            if dejavu(&ctx).is_none() {
                continue;
            }
            let shot = |ctx: &ApiContext, program: &mut Program| {
                treeview_proc(ctx, program, tree, 0x000F, 0, 0);
                (0..16).flat_map(|y| (0..250).map(move |x| (x, y))).map(|(x, y)| list_pixel(ctx, tree, x, y)).collect::<Vec<u32>>()
            };
            let whole = shot(&ctx, &mut program);
            program.write_bytes(text, &[&ansi[..], b"\0"].concat()).unwrap();
            for (field, value) in [(0, 0x11), (1, item), (4, text)] {
                view.set(&mut program, field, value);
            }
            treeview_proc(&ctx, &mut program, tree, 0x110D, 0, get); // TVM_SETITEMA
            let code_page = shot(&ctx, &mut program);
            assert_ne!(whole, code_page, "{ptr_size}: the label drawn whole");
        }
    }

    /// What the LABELS and LABELS6 guests check (scripts/guests/labels.c,
    /// #866, #885 to #887), as Windows answered them (windows-oracle
    /// runs 50404809600 and 50410055111: LABELS 106 checks, LABELS6 151,
    /// none failed): the check's name in the guest, and what it is in
    /// comctl32 version 5 and in version 6: `D` DrawTextW's (the ink of
    /// its kerned line, or DT_CALCRECT's width), `T` TextOutW's (or
    /// GetTextExtentPoint32W's width), 0 not checked in that version.
    /// The checks of numbers are in `LABELS_NUMBERS`, the ones other
    /// tests hold in `LABELS_ELSEWHERE`.
    const LABELS_CHECKS: [(&str, u8, u8); 39] = [
        ("TabbedTextOutW draws DrawTextW's line and returns its width", D, D),
        ("GetTabbedTextExtentW is DT_CALCRECT's width", D, D),
        ("DrawTextW kerns the text (DT_CALCRECT narrower than GetTextExtentPoint32W)", D, D),
        ("DrawTextW's ink is narrower than TextOutW's", D, D),
        ("the plain text is the same either way", D, D),
        ("a push button", D, D),
        ("a check box", D, D),
        ("a radio button", D, D),
        ("a group box", D, D),
        ("a static (SS_LEFT)", D, D),
        ("a static (SS_SIMPLE)", D, T),
        ("a static (SS_LEFTNOWORDWRAP)", D, D),
        ("a static (SS_CENTER)", D, D),
        ("a static (SS_NOPREFIX)", D, D),
        ("a static (SS_ENDELLIPSIS)", D, D),
        ("a list box's item", T, T),
        ("a list box's item (LBS_USETABSTOPS)", D, D),
        ("a drop-down list's field", T, D),
        ("a tab", T, D),
        ("a tab's width", T, D),
        ("a header item", T, D),
        ("a list view's column header", T, D),
        ("a list view's item", T, D),
        ("a list view's subitem", T, D),
        ("LVM_GETSTRINGWIDTHW", T, T),
        ("a column fitted to its items (LVSCW_AUTOSIZE)", T, T),
        ("a list-mode item's label (LVIR_LABEL)", D, D),
        ("a small-icon item's label (LVIR_LABEL)", D, D),
        ("a list-mode item", 0, D),
        ("a small-icon item", D, D),
        ("a tree item", T, T),
        ("a tree item's text rectangle", T, T),
        ("a toolbar button's text", D, D),
        ("a toolbar button's width", D, D),
        ("a status bar's text", T, D),
        ("a tool tip's text", T, D),
        ("a tool tip's width", T, D),
        ("a push button's ideal size (BCM_GETIDEALSIZE)", 0, D),
        ("a check box's ideal size (BCM_GETIDEALSIZE)", 0, D),
    ];
    const D: u8 = 1;
    const T: u8 = 2;

    /// The guest's checks of the numbers controls work out (#885 to
    /// #887; its `padding`, `equal` and the checks beside them): the
    /// check's name and how often comctl32 version 5's and version 6's
    /// run makes it.
    const LABELS_NUMBERS: [(&str, u8, u8); 33] = [
        ("a column fitted to its items (LVSCW_AUTOSIZE) is its text and 8 wide", 1, 1),
        ("a list-mode item's label (LVIR_LABEL) is its text and 12 wide", 1, 1),
        ("a small-icon item's label (LVIR_LABEL) is its text and 4 wide", 1, 1),
        ("a list toolbar's button without an image is its text and 11 wide", 1, 1),
        ("a tool tip is its text and 6 wide", 1, 0),
        ("a tool tip is its text and 13 wide", 0, 1),
        ("a tool tip's height, a line and 4 (5 in version 6)", 1, 1),
        ("TTM_ADJUSTRECT of (100,100)-(200,120)", 1, 1),
        ("a push button's ideal size (BCM_GETIDEALSIZE) is its text and 8 wide", 0, 1),
        ("a check box's ideal size (BCM_GETIDEALSIZE) is its text and 20 wide", 0, 1),
        ("a status bar's height in its font, a line and 7 (4 in version 6)", 1, 1),
        ("BCM_GETIDEALSIZE of version 5's button", 8, 0),
        ("version 5's button leaves BCM_GETIDEALSIZE's SIZE alone", 8, 0),
        ("BCM_GETIDEALSIZE of version 6's button", 0, 8),
        ("push", 0, 4),
        ("default push", 0, 4),
        ("check box", 0, 4),
        ("radio", 0, 4),
        ("3-state", 0, 4),
        ("group", 0, 4),
        ("push-like check", 0, 4),
        ("a button without text: BCM_GETIDEALSIZE is the size it has", 0, 7),
        ("a column fitted to a short text", 4, 4),
        ("the only column fitted to its header", 4, 4),
        ("a column fitted to its header", 4, 4),
        ("the last column fitted to its header", 4, 4),
        ("the last column fitted to its header after one 40 wide", 4, 4),
        ("a column fitted to its item \"x\"", 4, 4),
        ("a column fitted to empty subitems", 4, 4),
        ("a list toolbar's text button", 4, 4),
        ("a list toolbar's button \"x\"", 4, 4),
        ("a list toolbar's button height", 4, 4),
        ("a list toolbar's TB_GETBUTTONSIZE", 4, 4),
    ];

    /// The guest's checks that other unit tests hold: the name, how
    /// often in each version, and the test.
    const LABELS_ELSEWHERE: [(&str, u8, u8, &str); 15] = [
        ("a message box's text control measures as DT_CALCRECT", 1, 1, "otw-win32-core: a_message_boxes_text_control_is_as_wide_as_its_label_measures"),
        ("comctl32 exports TaskDialog and TaskDialogIndirect in version 6 only", 1, 1, "otw-win32-core: the_task_dialog_is_comctl32_version_6s_alone"),
        ("TaskDialog returns the button pressed (IDNO)", 0, 1, "taskdialog: a_task_dialog_ends_with_the_button_pressed"),
        ("a TaskDialog with no buttons named has OK", 0, 1, "taskdialog: a_task_dialogs_buttons_and_defaults"),
        ("closing a TaskDialog with a Cancel button is IDCANCEL", 0, 1, "taskdialog: a_task_dialog_ends_with_the_button_pressed"),
        ("TaskDialogIndirect returns the button, the radio button and the verification box", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
        ("a callback's S_FALSE to TDN_BUTTON_CLICKED keeps the dialog open", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
        ("the callback's notifications in Windows' order", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
        ("the callback is told TDN_CREATED", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
        ("the callback is told of the verification box, the radio button and the button", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
        ("the callback's last word is TDN_DESTROYED", 0, 1, "taskdialog: a_task_dialog_tells_its_callback_and_returns_what_was_chosen"),
        ("the default radio button and TDF_VERIFICATION_FLAG_CHECKED are what an untouched dialog returns", 0, 1, "taskdialog: a_task_dialog_ends_with_the_button_pressed"),
        ("TaskDialogIndirect with a wrong cbSize is E_INVALIDARG, its button 0", 0, 1, "taskdialog: a_task_dialogs_configuration_is_read_packed_in_both_layouts"),
        ("TaskDialogIndirect without a configuration is E_INVALIDARG", 0, 1, "taskdialog: a_task_dialogs_configuration_is_read_packed_in_both_layouts"),
        ("TDM_CLICK_BUTTON of an id no button has ends the dialog with that id", 0, 1, "taskdialog: a_task_dialog_ends_with_the_button_pressed"),
    ];

    /// The guest's run, on OTW's controls themselves: each control made
    /// in a window, given "AVATAR To office" in DejaVu Sans 16 and
    /// painted, its label's ink compared with DrawTextW's and TextOutW's
    /// of the same text, and the widths it works out from its label with
    /// DT_CALCRECT's and GetTextExtentPoint32W's, less the padding a
    /// text that does not kern ("nnnnn mm nnnnnn") shows.
    struct LabelsRun {
        ctx: ApiContext,
        memory: Sparse,
        v6: bool,
        font: u32,
        /// DT_CALCRECT, GetTextExtentPoint32W, DrawTextW's ink, TextOutW's.
        kerned: [i32; 4],
        plain: [i32; 4],
        done: Vec<&'static str>,
        failed: Vec<String>,
    }

    const LABELS_TOP: u32 = 0x20;
    const KERNED_AT: u32 = 0xA_0000;
    const PLAIN_AT: u32 = 0xA_0100;
    const KERNED_ANSI: u32 = 0xA_0200;
    const LABEL_LEN: u32 = 16;

    impl LabelsRun {
        fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
            crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, dll, &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
        }

        fn send(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
            user::send(&self.ctx, &mut self.memory, hwnd, msg, wparam, lparam)
        }

        fn rect_at(&mut self, at: u32) -> crate::win32::gfx::Rect {
            let mut v = |o: u32| self.memory.read_u32(at + o).unwrap() as i32;
            crate::win32::gfx::Rect::new(v(0), v(4), v(8), v(12))
        }

        fn set_rect(&mut self, at: u32, r: [i32; 4]) {
            for (i, v) in r.iter().enumerate() {
                self.memory.write_u32(at + 4 * i as u32, *v as u32);
            }
        }

        /// The guest's `dark` and `ink_of`: from the first to the last
        /// dark column of a rectangle.
        fn ink_of(s: &crate::win32::gfx::Surface, x0: i32, y0: i32, x1: i32, y1: i32) -> i32 {
            let dark = |c: u32| (((c >> 16) & 0xFF) * 2 + ((c >> 8) & 0xFF) * 5 + (c & 0xFF)) / 8 < 0x70;
            let columns: Vec<i32> = (x0..x1).filter(|&x| (y0..y1).any(|y| s.get(x, y).is_some_and(dark))).collect();
            columns.first().map_or(0, |first| columns.last().unwrap() - first + 1)
        }

        /// The guest's `measure`.
        fn measure(&mut self, text: u32) -> [i32; 4] {
            let (rect, n) = (0xA_1000, LABEL_LEN - if text == PLAIN_AT { 1 } else { 0 });
            let dc = self.call("GDI32.dll", "CreateCompatibleDC", &[0]);
            let bitmap = self.call("GDI32.dll", "CreateBitmap", &[600, 60, 1, 32, 0]);
            self.call("GDI32.dll", "SelectObject", &[dc, bitmap]);
            let font = self.font;
            self.call("GDI32.dll", "SelectObject", &[dc, font]);
            self.call("GDI32.dll", "SetBkMode", &[dc, 1]);
            self.call("GDI32.dll", "SetTextColor", &[dc, 0]);
            self.set_rect(rect, [0; 4]);
            self.call("USER32.dll", "DrawTextW", &[dc, text, n, rect, 0x400 | 0x20 | 0x800]);
            let calc = self.rect_at(rect).right;
            self.call("GDI32.dll", "GetTextExtentPoint32W", &[dc, text, n, rect]);
            let extent = self.rect_at(rect).left;
            let mut ink = [0; 3];
            for k in 0..3 {
                self.call("GDI32.dll", "PatBlt", &[dc, 0, 0, 600, 60, 0x00FF_0062]);
                match k {
                    0 => {
                        self.set_rect(rect, [10, 10, 600, 60]);
                        self.call("USER32.dll", "DrawTextW", &[dc, text, n, rect, 0x20 | 0x800 | 0x100]);
                    }
                    1 => {
                        self.call("GDI32.dll", "TextOutW", &[dc, 10, 10, text, n]);
                    }
                    _ => {
                        // TabbedTextOutW, the list box's and the menu's call.
                        let out = self.call("USER32.dll", "TabbedTextOutW", &[dc, 10, 10, text, n, 0, 0, 0]);
                        let tabbed = self.call("USER32.dll", "GetTabbedTextExtentW", &[dc, text, n, 0, 0]);
                        if text == KERNED_AT {
                            let drawn = Self::ink_of(self.ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap(), 0, 0, 600, 60);
                            self.check("TabbedTextOutW draws DrawTextW's line and returns its width", drawn == ink[0] && (out & 0xFFFF) as i32 == calc, format!("ink {drawn}, returned {}", out & 0xFFFF));
                            self.check("GetTabbedTextExtentW is DT_CALCRECT's width", (tabbed & 0xFFFF) as i32 == calc, format!("{}", tabbed & 0xFFFF));
                        }
                    }
                }
                ink[k] = Self::ink_of(self.ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap(), 0, 0, 600, 60);
            }
            self.call("GDI32.dll", "DeleteDC", &[dc]);
            self.call("GDI32.dll", "DeleteObject", &[bitmap]);
            [calc, extent, ink[0], ink[1]]
        }

        /// A check's row: its name and what it is in this version (a
        /// label's or a width's kind, or how often a number is checked).
        fn row(&self, what: &str) -> (&'static str, u8) {
            let rows = LABELS_CHECKS.iter().chain(LABELS_NUMBERS.iter());
            let row = rows.clone().find(|row| row.0 == what).unwrap_or_else(|| panic!("{what}: not one of the guest's checks"));
            (row.0, if self.v6 { row.2 } else { row.1 })
        }

        fn check(&mut self, what: &str, ok: bool, got: String) {
            let (what, times) = self.row(what);
            assert!(times != 0, "{what}: not checked in this version");
            self.done.push(what);
            if !ok {
                self.failed.push(format!("{what}: {got} (DT_CALCRECT {}, GetTextExtentPoint32W {}, DrawTextW's ink {}, TextOutW's {})", self.kerned[0], self.kerned[1], self.kerned[2], self.kerned[3]));
            }
        }

        fn expected(&self, what: &str) -> u8 {
            self.row(what).1
        }

        /// The guest's `equal`: a number a control works out.
        fn equal(&mut self, what: &str, got: i32, expect: i32) {
            self.check(what, got == expect, format!("{got}, not {expect}"));
        }

        /// The guest's `padding`: what a control adds to the plain text.
        fn padding(&mut self, what: &str, of_plain: i32, expect: i32) {
            let more = of_plain - self.plain[1];
            self.check(&format!("{what} is its text and {expect} wide"), more == expect, format!("its text and {more}"));
        }

        /// GetTextExtentPoint32W of a text in a font.
        fn extent(&mut self, font: u32, text: u32, n: u32) -> i32 {
            let dc = self.call("GDI32.dll", "CreateCompatibleDC", &[0]);
            self.call("GDI32.dll", "SelectObject", &[dc, font]);
            self.call("GDI32.dll", "GetTextExtentPoint32W", &[dc, text, n, 0xA_1000]);
            self.call("GDI32.dll", "DeleteDC", &[dc]);
            self.memory.read_u32(0xA_1000).unwrap() as i32
        }

        /// The guest's `line_of`: a font's tmHeight.
        fn line_of(&mut self, font: u32) -> i32 {
            let dc = self.call("GDI32.dll", "CreateCompatibleDC", &[0]);
            self.call("GDI32.dll", "SelectObject", &[dc, font]);
            self.call("GDI32.dll", "GetTextMetricsW", &[dc, 0xA_1100]);
            self.call("GDI32.dll", "DeleteDC", &[dc]);
            self.memory.read_u32(0xA_1100).unwrap() as i32
        }

        /// The guest's `measure` of another font.
        fn measure_in(&mut self, font: u32, text: u32) -> [i32; 4] {
            let own = std::mem::replace(&mut self.font, font);
            let measured = self.measure(text);
            self.font = own;
            measured
        }

        /// A window of the guest's that is not shown (its probes').
        fn hidden(&mut self, class: &str, text: &str, style: u32, width: i32, height: i32) -> u32 {
            let params = user::CreateParams { class: class.into(), title: text.as_bytes().to_vec(), style: 0x4000_0000 | style, width, height, parent: LABELS_TOP, wide: true, ..Default::default() };
            let hwnd = user::create_window(&self.ctx, &mut self.memory, params);
            assert_ne!(hwnd, 0, "{class}");
            hwnd
        }

        fn window_size(&self, hwnd: u32) -> (i32, i32) {
            self.ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height)).unwrap()
        }

        /// BCM_GETIDEALSIZE with the SIZE given: what it returns and
        /// the SIZE afterwards.
        fn ideal(&mut self, button: u32, size: (i32, i32)) -> (u32, (i32, i32)) {
            let at = 0xA_1200;
            self.memory.write_u32(at, size.0 as u32);
            self.memory.write_u32(at + 4, size.1 as u32);
            let result = self.send(button, 0x1601, 0, at);
            (result, (self.memory.read_u32(at).unwrap() as i32, self.memory.read_u32(at + 4).unwrap() as i32))
        }

        /// The guest's `label`: a label's ink is DrawTextW's or TextOutW's.
        fn label(&mut self, what: &str, ink: i32) {
            match self.expected(what) {
                0 => {}
                expect => self.check(what, ink == self.kerned[if expect == D { 2 } else { 3 }], format!("ink {ink}")),
            }
        }

        /// The guest's `width`: a width worked out from the kerned label
        /// and from the plain one.
        fn width(&mut self, what: &str, of_kerned: i32, of_plain: i32) {
            let text = of_kerned - (of_plain - self.plain[1]);
            let expect = self.expected(what);
            self.check(what, text == self.kerned[if expect == D { 0 } else { 1 }], format!("{of_kerned} for the kerned text, {of_plain} for the plain one: the text {text}"));
        }

        /// The guest's `child`.
        fn child(&mut self, class: &str, text: &str, style: u32, at: [i32; 4]) -> u32 {
            let params = user::CreateParams { class: class.into(), title: text.as_bytes().to_vec(), style: 0x5000_0000 | style, x: at[0], y: at[1], width: at[2], height: at[3], parent: LABELS_TOP, wide: true, ..Default::default() };
            let hwnd = user::create_window(&self.ctx, &mut self.memory, params);
            assert_ne!(hwnd, 0, "{class}");
            let font = self.font;
            self.send(hwnd, user::WM_SETFONT, font, 1);
            hwnd
        }

        /// The guest's `window_ink`: the window painted, and the ink of
        /// its client area in the rectangle given (a right or bottom of 0
        /// or less: from that edge).
        fn window_ink(&mut self, hwnd: u32, x0: i32, y0: i32, mut x1: i32, mut y1: i32) -> i32 {
            let (w, h) = user::client_size(self.ctx.shared.borrow().gui.window(hwnd).unwrap());
            {
                let mut shared = self.ctx.shared.borrow_mut();
                let window = shared.gui.window_mut(hwnd).unwrap();
                window.update = crate::win32::gfx::Region::from_rect(crate::win32::gfx::Rect::new(0, 0, w, h));
                window.erase = true;
            }
            self.send(hwnd, 0x000F, 0, 0);
            if x1 <= 0 {
                x1 += w;
            }
            if y1 <= 0 {
                y1 += h;
            }
            let mut shared = self.ctx.shared.borrow_mut();
            let (ox, oy) = user::with_painter(&mut shared, hwnd, true, |p| (p.ox, p.oy)).unwrap();
            // (A tool tip is a window of its own.)
            let top = user::dc_geometry(&shared.gui, hwnd, true).unwrap().0;
            Self::ink_of(&shared.gdi.surfaces[&top], ox + x0, oy + y0, ox + x1.min(w), oy + y1.min(h))
        }
    }

    fn labels_guest(v6: bool) -> Option<usize> {
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        // lfQuality NONANTIALIASED_QUALITY, as the guest's font.
        let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 3, face: b"DejaVu Sans".to_vec() };
        let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return None;
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.screen = (1024, 768);
            shared.uxtheme.themed = v6;
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: LABELS_TOP, wndproc: procs[0].0, class: "LabelsTop".into(), width: 720, height: 640, visible: true, ..Default::default() });
            shared.gui.active_hwnd = LABELS_TOP;
            // A white window, as the guest's.
            let shared = &mut *shared;
            user::ensure_surface(shared, LABELS_TOP);
            let surface = shared.gdi.surfaces.get_mut(&LABELS_TOP).unwrap();
            for (x, y) in (0..720).flat_map(|x| (0..640).map(move |y| (x, y))) {
                surface.put(x, y, 0xFF_FFFF);
            }
        }
        let mut run = LabelsRun { ctx, memory: Sparse::default(), v6, font, kerned: [0; 4], plain: [0; 4], done: Vec::new(), failed: Vec::new() };
        let (kerned_text, plain_text) = ("AVATAR To office", "nnnnn mm nnnnnn");
        run.memory.write_bytes(KERNED_AT, &crate::win32::nt6::testing::wide(kerned_text));
        run.memory.write_bytes(PLAIN_AT, &crate::win32::nt6::testing::wide(plain_text));
        run.memory.write_bytes(KERNED_ANSI, b"AVATAR To office\0");
        run.plain = run.measure(PLAIN_AT);
        let kerned = run.measure(KERNED_AT);
        run.kerned = kerned;
        let (kerned, plain) = (run.kerned, run.plain);
        run.check("DrawTextW kerns the text (DT_CALCRECT narrower than GetTextExtentPoint32W)", kerned[0] < kerned[1], String::new());
        run.check("DrawTextW's ink is narrower than TextOutW's", kerned[2] < kerned[3], String::new());
        run.check("the plain text is the same either way", plain[0] == plain[1] && plain[2] == plain[3], format!("{plain:?}"));

        // user32's controls.
        let push = run.child("Button", kerned_text, 0, [10, 10, 220, 30]);
        let checkbox = run.child("Button", kerned_text, 3, [10, 45, 220, 24]);
        let radio = run.child("Button", kerned_text, 9, [10, 72, 220, 24]);
        let group = run.child("Button", kerned_text, 7, [10, 100, 220, 44]);
        let statics = [("a static (SS_LEFT)", 0), ("a static (SS_SIMPLE)", 0xB), ("a static (SS_LEFTNOWORDWRAP)", 0xC), ("a static (SS_CENTER)", 1), ("a static (SS_NOPREFIX)", 0x80), ("a static (SS_ENDELLIPSIS)", 0x4000)];
        let statics: Vec<(&'static str, u32)> = statics.iter().enumerate().map(|(k, &(what, style))| (what, run.child("Static", kerned_text, style, [10, 150 + 25 * k as i32, 220, 22]))).collect();
        // LBS_NOINTEGRALHEIGHT; LBS_USETABSTOPS.
        let list = run.child("ListBox", "", 0x100, [10, 300, 220, 30]);
        run.send(list, 0x0180, 0, KERNED_ANSI);
        let tabbed = run.child("ListBox", "", 0x100 | 0x80, [10, 335, 220, 30]);
        run.send(tabbed, 0x0180, 0, KERNED_ANSI);
        // CBS_DROPDOWNLIST.
        let combo = run.child("ComboBox", "", 3, [10, 370, 220, 200]);
        run.send(combo, 0x0143, 0, KERNED_ANSI);
        run.send(combo, 0x014E, 0, 0);
        // comctl32's.
        let (item, rect, rect2) = (0xA_2000, 0xA_3000, 0xA_3010);
        let tab = run.child("SysTabControl32", "", 0, [250, 10, 420, 40]);
        for (index, text) in [KERNED_AT, PLAIN_AT].into_iter().enumerate() {
            run.memory.write_u32(item, 1); // TCIF_TEXT
            run.memory.write_u32(item + 12, text);
            run.send(tab, 0x133E, index as u32, item); // TCM_INSERTITEMW
        }
        let header = run.child("SysHeader32", "", 0, [250, 55, 420, 26]);
        for (offset, value) in [(0, 1 | 2 | 4), (4, 300), (8, KERNED_AT), (12, 0), (16, 0), (20, 0x4000)] {
            run.memory.write_u32(item + offset, value); // HDI_WIDTH | HDI_TEXT | HDI_FORMAT, HDF_STRING
        }
        run.send(header, 0x120A, 0, item); // HDM_INSERTITEMW
        let column = |run: &mut LabelsRun, list: u32, index: u32, text: u32, width: u32| {
            for (offset, value) in [(0, 2 | 4 | 8), (4, 0), (8, width), (12, text), (16, 0), (20, index)] {
                run.memory.write_u32(item + offset, value); // LVCF_WIDTH | LVCF_TEXT | LVCF_SUBITEM
            }
            run.send(list, 0x1061, index, item) // LVM_INSERTCOLUMNW
        };
        let set_item = |run: &mut LabelsRun, list: u32, sub: u32, text: u32| {
            for (offset, value) in [(0, 1), (4, 0), (8, sub), (12, 0), (16, 0), (20, text)] {
                run.memory.write_u32(item + offset, value); // LVIF_TEXT
            }
            run.send(list, if sub == 0 { 0x104D } else { 0x104C }, 0, item) // LVM_INSERTITEMW, LVM_SETITEMW
        };
        run.memory.write_bytes(0xA_0300, &crate::win32::nt6::testing::wide("x"));
        let lv = run.child("SysListView32", "", LVS_REPORT, [250, 90, 420, 70]);
        column(&mut run, lv, 0, KERNED_AT, 200);
        column(&mut run, lv, 1, 0xA_0300, 200);
        set_item(&mut run, lv, 0, KERNED_AT);
        set_item(&mut run, lv, 1, KERNED_AT);
        // A list of kerned items and one of plain ones, for the fitted
        // column and the icon labels.
        let (mut lvs, mut icons, mut smalls) = ([0; 2], [0; 2], [0; 2]);
        for (k, text) in [KERNED_AT, PLAIN_AT].into_iter().enumerate() {
            let x = 250 + k as i32 * 215;
            lvs[k] = run.child("SysListView32", "", LVS_REPORT, [x, 165, 205, 50]);
            column(&mut run, lvs[k], 0, text, 30);
            set_item(&mut run, lvs[k], 0, text);
            icons[k] = run.child("SysListView32", "", 3, [x, 220, 205, 40]); // LVS_LIST
            set_item(&mut run, icons[k], 0, text);
            smalls[k] = run.child("SysListView32", "", 2, [x, 265, 205, 40]); // LVS_SMALLICON
            set_item(&mut run, smalls[k], 0, text);
        }
        let tree = run.child("SysTreeView32", "", 0, [250, 310, 420, 50]);
        let mut tree_items = [0; 2];
        for (k, text) in [KERNED_AT, PLAIN_AT].into_iter().enumerate() {
            for (offset, value) in [(0, 0), (4, 0xFFFF_0002), (8, 1), (12, 0), (16, 0), (20, 0), (24, text)] {
                run.memory.write_u32(item + offset, value); // TVI_LAST, TVIF_TEXT
            }
            tree_items[k] = run.send(tree, 0x1132, 0, item); // TVM_INSERTITEMW
        }
        // TBSTYLE_LIST | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER.
        let bar = run.child("ToolbarWindow32", "", 0x1000 | 0x8 | 0x4 | 0x40, [250, 365, 420, 34]);
        run.send(bar, 0x41E, 20, 0); // TB_BUTTONSTRUCTSIZE
        for (k, text) in [KERNED_AT, PLAIN_AT].into_iter().enumerate() {
            let at = item + 20 * k as u32;
            // I_IMAGENONE; TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT.
            for (offset, value) in [(0, -2i32 as u32), (4, 100 + k as u32), (8, 0x04 | 0x50 << 8), (12, 0), (16, text)] {
                run.memory.write_u32(at + offset, value);
            }
        }
        run.send(bar, 0x444, 2, item); // TB_ADDBUTTONSW
        run.send(bar, 0x421, 0, 0); // TB_AUTOSIZE
        let status = run.child("msctls_statusbar32", "", 0, [0, 0, 0, 0]);
        run.send(status, 0x0005, 0, 0);
        run.send(status, 0x040B, 0, KERNED_AT); // SB_SETTEXTW
        // A tool tip shown where it is told to be: WS_EX_TOPMOST;
        // WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP; TTF_TRACK | TTF_ABSOLUTE.
        let tool = 0xA_4000;
        let tip = {
            let params = user::CreateParams { ex_style: 8, class: "tooltips_class32".into(), style: 0x8000_0000 | 3, parent: LABELS_TOP, wide: true, ..Default::default() };
            user::create_window(&run.ctx, &mut run.memory, params)
        };
        assert_ne!(tip, 0, "the tool tip");
        for (offset, value) in [(0, 40), (4, 0x20 | 0x80), (8, LABELS_TOP), (12, 1), (16, 0), (20, 0), (24, 0), (28, 0), (32, 0), (36, KERNED_AT)] {
            run.memory.write_u32(tool + offset, value);
        }
        run.send(tip, user::WM_SETFONT, font, 1);
        run.send(tip, 0x432, 0, tool); // TTM_ADDTOOLW
        run.send(tip, 0x412, 0, 300 | 470 << 16); // TTM_TRACKPOSITION
        run.send(tip, 0x411, 1, tool); // TTM_TRACKACTIVATE

        let ink = run.window_ink(push, 5, 4, -5, -4);
        run.label("a push button", ink);
        let ink = run.window_ink(checkbox, 15, 0, 0, 0);
        run.label("a check box", ink);
        let ink = run.window_ink(radio, 15, 0, 0, 0);
        run.label("a radio button", ink);
        let ink = run.window_ink(group, 7, 0, -4, 18);
        run.label("a group box", ink);
        for (what, hwnd) in statics {
            let ink = run.window_ink(hwnd, 0, 0, 0, 0);
            run.label(what, ink);
        }
        let ink = run.window_ink(list, 0, 0, 0, 0);
        run.label("a list box's item", ink);
        let ink = run.window_ink(tabbed, 0, 0, 0, 0);
        run.label("a list box's item (LBS_USETABSTOPS)", ink);
        let ink = run.window_ink(combo, 2, 2, -22, -2);
        run.label("a drop-down list's field", ink);
        {
            run.send(tab, 0x130A, 0, rect); // TCM_GETITEMRECT
            run.send(tab, 0x130A, 1, rect2);
            let (a, b) = (run.rect_at(rect), run.rect_at(rect2));
            let ink = run.window_ink(tab, a.left + 2, a.top + 2, a.right - 2, a.bottom - 1);
            run.label("a tab", ink);
            run.width("a tab's width", a.width(), b.width());
        }
        let ink = run.window_ink(header, 2, 2, 298, -2);
        run.label("a header item", ink);
        // (#885) In the font WM_SETFONT gave it.
        let ink = run.window_ink(status, 2, 2, -24, -1);
        run.label("a status bar's text", ink);
        {
            let columns = run.send(lv, 0x101F, 0, 0); // LVM_GETHEADER
            assert_ne!(columns, 0, "LVM_GETHEADER");
            run.set_rect(rect, [0; 4]); // LVIR_BOUNDS
            run.send(lv, 0x100E, 0, rect); // LVM_GETITEMRECT
            let row = run.rect_at(rect);
            run.set_rect(rect, [0, 1, 0, 0]);
            run.send(lv, 0x1038, 0, rect); // LVM_GETSUBITEMRECT
            let sub = run.rect_at(rect);
            // (The list paints its rows; its header is a window of its own.)
            let item_ink = run.window_ink(lv, 0, row.top, 199, row.bottom);
            let sub_ink = run.window_ink(lv, sub.left + 1, sub.top, sub.right, sub.bottom);
            let ink = run.window_ink(columns, 2, 2, 198, -2);
            run.label("a list view's column header", ink);
            run.label("a list view's item", item_ink);
            run.label("a list view's subitem", sub_ink);
            let (of_kerned, of_plain) = (run.send(lv, 0x1057, 0, KERNED_AT) as i32, run.send(lv, 0x1057, 0, PLAIN_AT) as i32); // LVM_GETSTRINGWIDTHW
            run.width("LVM_GETSTRINGWIDTHW", of_kerned, of_plain);
            let (mut fitted, mut list_label, mut small_label) = ([0; 2], [0; 2], [0; 2]);
            for k in 0..2 {
                run.send(lvs[k], 0x101E, 0, u32::MAX); // LVM_SETCOLUMNWIDTH, LVSCW_AUTOSIZE
                fitted[k] = run.send(lvs[k], 0x101D, 0, 0) as i32; // LVM_GETCOLUMNWIDTH
                run.set_rect(rect, [2, 0, 0, 0]); // LVIR_LABEL
                run.send(icons[k], 0x100E, 0, rect);
                list_label[k] = run.rect_at(rect).width();
                run.set_rect(rect, [2, 0, 0, 0]);
                run.send(smalls[k], 0x100E, 0, rect);
                small_label[k] = run.rect_at(rect).width();
            }
            run.width("a column fitted to its items (LVSCW_AUTOSIZE)", fitted[0], fitted[1]);
            run.padding("a column fitted to its items (LVSCW_AUTOSIZE)", fitted[1], 8);
            run.padding("a list-mode item's label (LVIR_LABEL)", list_label[1], 12);
            run.padding("a small-icon item's label (LVIR_LABEL)", small_label[1], 4);
            run.width("a list-mode item's label (LVIR_LABEL)", list_label[0], list_label[1]);
            run.width("a small-icon item's label (LVIR_LABEL)", small_label[0], small_label[1]);
            let ink = run.window_ink(icons[0], 0, 0, 0, 0);
            run.label("a list-mode item", ink);
            let ink = run.window_ink(smalls[0], 0, 0, 0, 0);
            run.label("a small-icon item", ink);
        }
        {
            let mut rects = [crate::win32::gfx::Rect::new(0, 0, 0, 0); 2];
            for k in 0..2 {
                run.set_rect(rect, [tree_items[k] as i32, 0, 0, 0]);
                assert_ne!(run.send(tree, 0x1104, 1, rect), 0, "TVM_GETITEMRECT");
                rects[k] = run.rect_at(rect);
            }
            let ink = run.window_ink(tree, 0, rects[0].top, 0, rects[0].bottom);
            run.label("a tree item", ink);
            run.width("a tree item's text rectangle", rects[0].width(), rects[1].width());
        }
        {
            run.send(bar, 0x41D, 0, rect); // TB_GETITEMRECT
            run.send(bar, 0x41D, 1, rect2);
            let (a, b) = (run.rect_at(rect), run.rect_at(rect2));
            let ink = run.window_ink(bar, a.left + 2, a.top + 2, a.right - 2, a.bottom - 2);
            run.label("a toolbar button's text", ink);
            run.width("a toolbar button's width", a.width(), b.width());
            // (#886) A TBSTYLE_LIST button without an image (I_IMAGENONE).
            run.padding("a list toolbar's button without an image", b.width(), 11);
        }
        let line = run.line_of(font);
        {
            // (#885) In the font WM_SETFONT gave it.
            let a = run.window_size(tip);
            let shown = run.ctx.shared.borrow().gui.window(tip).is_some_and(|w| w.visible);
            let ink = if shown { run.window_ink(tip, 2, 2, -2, -2) } else { 0 };
            run.memory.write_u32(tool + 36, PLAIN_AT);
            run.send(tip, 0x439, 0, tool); // TTM_UPDATETIPTEXTW
            let b = run.window_size(tip);
            run.label("a tool tip's text", ink);
            run.width("a tool tip's width", a.0, b.0);
            run.padding("a tool tip", b.0, if v6 { 13 } else { 6 });
            run.equal("a tool tip's height, a line and 4 (5 in version 6)", b.1, line + if v6 { 5 } else { 4 });
            run.set_rect(rect, [100, 100, 200, 120]);
            run.send(tip, 0x41F, 1, rect); // TTM_ADJUSTRECT
            let adjusted = run.rect_at(rect);
            let wanted = if v6 { crate::win32::gfx::Rect::new(94, 98, 205, 121) } else { crate::win32::gfx::Rect::new(97, 98, 202, 121) };
            run.check("TTM_ADJUSTRECT of (100,100)-(200,120)", adjusted == wanted, format!("{adjusted:?}"));
            run.send(tip, 0x411, 0, tool);
        }
        if v6 {
            // (#887)
            for (what, button, more) in [("a push button's ideal size (BCM_GETIDEALSIZE)", push, 8), ("a check box's ideal size (BCM_GETIDEALSIZE)", checkbox, 20)] {
                let a = run.ideal(button, (0, 0)).1;
                run.call("USER32.dll", "SetWindowTextW", &[button, PLAIN_AT]);
                let b = run.ideal(button, (0, 0)).1;
                run.width(what, a.0, b.0);
                run.padding(what, b.0, more);
            }
        }
        // The guest's `probes`: the sizes controls work out from their
        // font and text (#885, #886, #887).
        let (empty, x, zero) = (0xA_0310, 0xA_0300, 0xA_0340);
        run.memory.write_bytes(empty, &crate::win32::nt6::testing::wide(""));
        run.memory.write_bytes(0xA_0320, &crate::win32::nt6::testing::wide("nn"));
        run.memory.write_bytes(0xA_0330, &crate::win32::nt6::testing::wide("nnn"));
        run.memory.write_bytes(zero, &crate::win32::nt6::testing::wide("0"));
        let status_height = run.window_size(status).1;
        run.equal("a status bar's height in its font, a line and 7 (4 in version 6)", status_height, line + if v6 { 4 } else { 7 });
        {
            // BCM_GETIDEALSIZE of each kind of button, in two fonts.
            let lf = crate::win32::gdi::LogFont { height: -24, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"DejaVu Sans".to_vec() };
            let big = run.ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
            let big_plain = run.measure_in(big, PLAIN_AT);
            let (zero, big_zero, big_line) = (run.extent(font, zero, 1), run.extent(big, zero, 1), run.line_of(big));
            // BS_PUSHBUTTON, BS_DEFPUSHBUTTON, BS_AUTOCHECKBOX,
            // BS_AUTORADIOBUTTON, BS_AUTO3STATE, BS_GROUPBOX, BS_PUSHLIKE,
            // BS_MULTILINE.
            let kinds = [("push", 0), ("default push", 1), ("check box", 3), ("radio", 9), ("3-state", 6), ("group", 7), ("push-like check", 3 | 0x1000), ("multiline push", 0x2000)];
            for (k, (name, style)) in kinds.into_iter().enumerate() {
                let button = run.hidden("Button", plain_text, style, 50, 20);
                run.send(button, user::WM_SETFONT, font, 1);
                let (result, s) = run.ideal(button, (-1, -1));
                run.send(button, user::WM_SETFONT, big, 1);
                let g = run.ideal(button, (-1, -1)).1;
                run.call("USER32.dll", "SetWindowTextW", &[button, empty]);
                let e = run.ideal(button, (-1, -1)).1;
                if !v6 {
                    run.equal("BCM_GETIDEALSIZE of version 5's button", result as i32, 0);
                    run.check("version 5's button leaves BCM_GETIDEALSIZE's SIZE alone", s == (-1, -1), format!("{s:?}"));
                } else {
                    // A push button: its text and 8 each way; a check box
                    // or a radio button: its text and 2, its mark's 13
                    // and half a "0", a line and 2 high; a push-like one
                    // both; a three-state box and a group box: the size
                    // they have.
                    let (mark, push, own) = (k == 2 || k == 3 || k == 6, k < 2 || k == 6, k == 4 || k == 5);
                    let more = if push { 8 } else { 2 };
                    run.equal("BCM_GETIDEALSIZE of version 6's button", result as i32, 1);
                    if k < 7 {
                        run.equal(name, s.0, if own { 50 } else { plain[0] + more + if mark { 13 + zero / 2 } else { 0 } });
                        run.equal(name, s.1, if own { 20 } else { line + more });
                        run.equal(name, g.0, if own { 50 } else { big_plain[0] + more + if mark { 13 + big_zero / 2 } else { 0 } });
                        run.equal(name, g.1, if own { 20 } else { big_line + more });
                        run.check("a button without text: BCM_GETIDEALSIZE is the size it has", e == (50, 20), format!("{e:?}"));
                    }
                }
                run.call("USER32.dll", "DestroyWindow", &[button]);
            }
            run.call("GDI32.dll", "DeleteObject", &[big]);
        }
        // A fitted column in lists of two widths, with a border and
        // without (LVSCW_AUTOSIZE -1, LVSCW_AUTOSIZE_USEHEADER -2).
        for k in 0..4 {
            let wide = if k & 1 != 0 { 300 } else { 205 };
            let list = run.hidden("SysListView32", "", LVS_REPORT | if k & 2 != 0 { 0x0080_0000 } else { 0 }, wide, 60);
            run.send(list, user::WM_SETFONT, font, 1);
            column(&mut run, list, 0, PLAIN_AT, 30);
            set_item(&mut run, list, 0, x);
            let set_text = |run: &mut LabelsRun, text: u32| {
                for (offset, value) in [(0, 1), (4, 0), (8, 0), (12, 0), (16, 0), (20, text)] {
                    run.memory.write_u32(item + offset, value);
                }
                run.send(list, 0x1074, 0, item); // LVM_SETITEMTEXTW
            };
            let fitted = |run: &mut LabelsRun, column: u32, how: i32| {
                run.send(list, 0x101E, column, how as u32); // LVM_SETCOLUMNWIDTH
                run.send(list, 0x101D, column, 0) as i32 // LVM_GETCOLUMNWIDTH
            };
            if k == 0 {
                // How narrow a fitted column gets: its text and 8; no
                // narrower than 25 in version 6.
                for text in [empty, x, 0xA_0320, 0xA_0330] {
                    set_text(&mut run, text);
                    let width = fitted(&mut run, 0, -1);
                    let text = run.send(list, 0x1057, 0, text) as i32;
                    run.equal("a column fitted to a short text", width, if v6 && text + 8 < 25 { 25 } else { text + 8 });
                }
                set_text(&mut run, x);
            }
            let only = fitted(&mut run, 0, -2);
            let items = fitted(&mut run, 0, -1);
            column(&mut run, list, 1, KERNED_AT, 30);
            let first = fitted(&mut run, 0, -2);
            let last = fitted(&mut run, 1, -2);
            let last_items = fitted(&mut run, 1, -1);
            run.send(list, 0x101E, 0, 40);
            let narrow = fitted(&mut run, 1, -2);
            // The only (the last) column: the rest of the list's window,
            // its border included; another: its header's text and 12;
            // the last no narrower than that. An empty subitem column:
            // 12 (25 in version 6).
            let x_wide = run.extent(font, x, 1);
            run.equal("the only column fitted to its header", only, wide);
            run.equal("a column fitted to its header", first, plain[1] + 12);
            run.equal("the last column fitted to its header", last, (wide - first).max(kerned[1] + 12));
            run.equal("the last column fitted to its header after one 40 wide", narrow, wide - 40);
            run.equal("a column fitted to its item \"x\"", items, if v6 { 25 } else { x_wide + 8 });
            run.equal("a column fitted to empty subitems", last_items, if v6 { 25 } else { 12 });
            run.call("USER32.dll", "DestroyWindow", &[list]);
        }
        // A TBSTYLE_LIST toolbar's text buttons with and without images.
        for k in 0..4 {
            let bar = run.hidden("ToolbarWindow32", "", 0x1000 | 0x8 | 0x4 | 0x40, 600, 40);
            run.send(bar, 0x41E, 20, 0); // TB_BUTTONSTRUCTSIZE
            run.send(bar, user::WM_SETFONT, font, 1);
            let mut images = 0;
            if k & 1 != 0 {
                images = run.call("COMCTL32.dll", "ImageList_Create", &[16, 16, 0x20, 1, 1]);
                assert_ne!(images, 0, "ImageList_Create");
                let bitmap = run.call("GDI32.dll", "CreateBitmap", &[16, 16, 1, 32, 0]);
                run.call("COMCTL32.dll", "ImageList_Add", &[images, bitmap, 0]);
                run.call("GDI32.dll", "DeleteObject", &[bitmap]);
                run.send(bar, 0x430, 0, images); // TB_SETIMAGELIST
            }
            for n in 0..3u32 {
                // I_IMAGENONE or image 0; TBSTATE_ENABLED, BTNS_AUTOSIZE
                // (| BTNS_SHOWTEXT).
                let style = 0x10 | if n < 2 { 0x40 } else { 0 };
                for (offset, value) in [(0, if k & 2 != 0 { 0 } else { -2i32 as u32 }), (4, 200 + n), (8, 0x04 | style << 8), (12, 0), (16, if n == 1 { x } else { PLAIN_AT })] {
                    run.memory.write_u32(item + 20 * n + offset, value);
                }
            }
            run.send(bar, 0x444, 3, item); // TB_ADDBUTTONSW
            run.send(bar, 0x421, 0, 0); // TB_AUTOSIZE
            let x_wide = run.extent(font, x, 1);
            run.send(bar, 0x41D, 0, rect); // TB_GETITEMRECT
            run.send(bar, 0x41D, 1, rect2);
            let (a, b) = (run.rect_at(rect), run.rect_at(rect2));
            let size = run.send(bar, 0x43A, 0, 0); // TB_GETBUTTONSIZE
            // A button whose image is I_IMAGENONE: its text and 11; one
            // with an image (an image list or none): 31;
            // TB_GETBUTTONSIZE: 27.
            let more = if k & 2 != 0 { 31 } else { 11 };
            run.equal("a list toolbar's text button", a.width(), plain[1] + more);
            run.equal("a list toolbar's button \"x\"", b.width(), x_wide + more);
            run.equal("a list toolbar's button height", a.height(), line + 6);
            run.equal("a list toolbar's TB_GETBUTTONSIZE", (size & 0xFFFF) as i32, plain[1] + 27);
            run.call("USER32.dll", "DestroyWindow", &[bar]);
            if images != 0 {
                run.call("COMCTL32.dll", "ImageList_Destroy", &[images]);
            }
        }
        assert!(run.failed.is_empty(), "comctl32 version {}: {:#?}", if v6 { 6 } else { 5 }, run.failed);
        // Every check of the guest's for this version was made, as
        // often as the guest makes it.
        let wanted = LABELS_CHECKS.iter().map(|row| (row.0, (row.1 != 0) as u8, (row.2 != 0) as u8)).chain(LABELS_NUMBERS.iter().copied());
        for (what, v5s, v6s) in wanted {
            assert_eq!(run.done.iter().filter(|done| **done == what).count(), if v6 { v6s } else { v5s } as usize, "{what}");
        }
        // DT_CALCRECT, GetTextExtentPoint32W, DrawTextW's ink and
        // TextOutW's: 128, 136, 127 and 135 on Windows, and the plain
        // text 150 by both (run 50410055111). The widths are Windows'
        // since #888 and the ink since #904: the glyphs are drawn from
        // the outlines the font's instructions fit, which the widths
        // come from, so the ink is inside them.
        assert_eq!((kerned[0], kerned[1], plain[0], plain[1]), (128, 136, 150, 150), "{kerned:?} {plain:?}");
        assert_eq!((kerned[2], kerned[3]), (127, 135), "{kerned:?}");
        Some(run.done.len())
    }

    /// The guest's checks held elsewhere, in comctl32 version 5 and 6.
    fn labels_elsewhere() -> (usize, usize) {
        LABELS_ELSEWHERE.iter().fold((0, 0), |(a, b), row| (a + row.1 as usize, b + row.2 as usize))
    }

    /// #893: the LABELS guest's checks (LABELS.EXE: 106, with the two
    /// other tests hold) on OTW's controls, without the guest.
    #[test]
    fn the_labels_guests_checks_hold_in_comctl32_version_5() {
        assert!(labels_guest(false).is_none_or(|checks| checks + labels_elsewhere().0 == 106));
    }

    /// #893: LABELS6.EXE's 151 (a list-mode item's ink, the ideal sizes
    /// and the task dialog too).
    #[test]
    fn the_labels_guests_checks_hold_in_comctl32_version_6() {
        assert!(labels_guest(true).is_none_or(|checks| checks + labels_elsewhere().1 == 151));
    }

    ::std::thread_local! {
        /// The list a test's PFNLVCOMPARE reaches from inside the sort
        /// (LVSORT's callbacks send it messages), and its calls so far.
        static SORTED_LIST: core::cell::RefCell<Option<(ApiContext, u32)>> = const { core::cell::RefCell::new(None) };
        static SORT_CALLS: core::cell::Cell<i32> = const { core::cell::Cell::new(0) };
    }

    /// Send the list being sorted a message from inside its sort's
    /// callback, with memory of the callback's own.
    fn from_the_callback<R>(f: impl FnOnce(&ApiContext, &mut Program, u32) -> R) -> R {
        let (ctx, list) = SORTED_LIST.with(|s| s.borrow().clone()).expect("a list being sorted");
        let ptr_size = if ctx.shared.borrow().x64 { 8 } else { 4 };
        f(&ctx, &mut Program::new(ptr_size), list)
    }

    /// One more call of the callback; how many so far.
    fn sort_call() -> i32 {
        SORT_CALLS.with(|c| {
            c.set(c.get() + 1);
            c.get()
        })
    }

    /// What LVSORT.EXE and LVSORT32.EXE (lvsort.c until #1048, #712,
    /// #725) print of their sorted lists and of callbacks that do not
    /// order, line by line as on Windows: where each item of an
    /// LVS_SORTASCENDING and an LVS_SORTDESCENDING list went and their
    /// order, a callback label refused, a renamed item moved; a sort by
    /// "always after" and one by a running counter keeping all 20 items;
    /// a sort from inside a sort failing; a sort whose callback deleted
    /// an item failing, the item gone; LVM_INSERTITEM's indexes. Both
    /// layouts.
    #[test]
    fn lvsorts_lists_sort_and_survive_their_callbacks_as_on_windows() {
        const FRUIT: [&str; 6] = ["pear", "Apple", "banana", "apple", "0", "cherry"];
        for ptr_size in [4, 8] {
            // "asc 0 0 1 0 0 4: 0 apple Apple banana cherry pear"
            let (ctx, mut program, ascending) = program_list(ptr_size, LVS_LIST | LVS_SORTASCENDING);
            let placed: Vec<u32> = FRUIT.iter().enumerate().map(|(n, label)| insert_item(&ctx, &mut program, ascending, Some(label), 0, n as u32, 0)).collect();
            assert_eq!(placed, [0, 0, 1, 0, 0, 4], "{ptr_size}");
            assert_eq!(labels_of(&ctx, ascending), ["0", "apple", "Apple", "banana", "cherry", "pear"], "{ptr_size}");
            // "desc 0 1 1 3 4 1: pear cherry banana Apple apple 0"
            let (dctx, mut dprogram, descending) = program_list(ptr_size, LVS_LIST | LVS_SORTDESCENDING);
            let placed: Vec<u32> = FRUIT.iter().enumerate().map(|(n, label)| insert_item(&dctx, &mut dprogram, descending, Some(label), 0, n as u32, 0)).collect();
            assert_eq!(placed, [0, 1, 1, 3, 4, 1], "{ptr_size}");
            assert_eq!(labels_of(&dctx, descending), ["pear", "cherry", "banana", "Apple", "apple", "0"], "{ptr_size}");
            // "callback -1 6"
            assert_eq!(insert_item(&ctx, &mut program, ascending, None, 0, 9, 0), u32::MAX, "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, ascending, 0x1004, 0, 0), 6, "{ptr_size}");
            // "relabel 0 apple Apple cherry pear zucchini"
            set_item_text(&ctx, &mut program, ascending, 3, 0, Some("zucchini"));
            assert_eq!(labels_of(&ctx, ascending), ["0", "apple", "Apple", "cherry", "pear", "zucchini"], "{ptr_size}");
            // "sortedinsert 4: 0 apple Apple cherry kiwi pear zucchini"
            assert_eq!(insert_item(&ctx, &mut program, ascending, Some("kiwi"), u32::MAX, 0, 0), 4, "{ptr_size}");
            assert_eq!(labels_of(&ctx, ascending), ["0", "apple", "Apple", "cherry", "kiwi", "pear", "zucchini"], "{ptr_size}");

            // The hidden list of 20 items, lParams 0..20.
            let (ctx, mut program, chaos) = program_list(ptr_size, LVS_REPORT);
            for i in 0..20 {
                assert_eq!(insert_item(&ctx, &mut program, chaos, Some("x"), i, i, 0), i);
            }
            SORTED_LIST.with(|s| *s.borrow_mut() = Some((ctx.clone(), chaos)));
            let count_and_sum = |ctx: &ApiContext| {
                let rows = rows(ctx, chaos);
                (rows.len(), rows.iter().map(|r| r.1).sum::<u32>())
            };
            // "always 1 20 190"
            program.compare = Some(|_, _, _| 1);
            assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1030, 0, COMPARE_PROC), 1, "{ptr_size}: always");
            assert_eq!(count_and_sum(&ctx), (20, 190), "{ptr_size}: always");
            // "random 1 20 190": LVM_SORTITEMSEX, by a running counter.
            SORT_CALLS.with(|c| c.set(0));
            program.compare = Some(|_, _, _| sort_call() % 3 - 1);
            assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1051, 0, COMPARE_PROC), 1, "{ptr_size}: random");
            assert_eq!(count_and_sum(&ctx), (20, 190), "{ptr_size}: random");
            // "nested 1 0 20": the first call sorts the list again.
            SORT_CALLS.with(|c| c.set(-2));
            program.compare = Some(|a, b, _| {
                if SORT_CALLS.with(|c| c.get()) == -2 {
                    let inner = from_the_callback(|ctx, memory, list| {
                        memory.compare = Some(|_, _, _| 1);
                        listview_proc(ctx, memory, list, 0x1030, 0, COMPARE_PROC)
                    });
                    SORT_CALLS.with(|c| c.set(inner as i32));
                }
                a as i32 - b as i32
            });
            assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1030, 0, COMPARE_PROC), 1, "{ptr_size}: nested");
            assert_eq!(SORT_CALLS.with(|c| c.get()), 0, "{ptr_size}: the sort inside failed");
            assert_eq!(rows(&ctx, chaos).iter().map(|r| r.1).collect::<Vec<_>>(), (0..20).collect::<Vec<_>>(), "{ptr_size}: nested, by lParam");
            // "deleting 0 19": the third call deletes item 0.
            SORT_CALLS.with(|c| c.set(0));
            program.compare = Some(|a, b, _| {
                if sort_call() == 3 {
                    from_the_callback(|ctx, memory, list| listview_proc(ctx, memory, list, 0x1008, 0, 0));
                }
                a as i32 - b as i32
            });
            assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1030, 0, COMPARE_PROC), 0, "{ptr_size}: deleting");
            assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1004, 0, 0), 19, "{ptr_size}: deleting");
            assert!(!with_list(&ctx, chaos, |l| l.sorting), "{ptr_size}: the sort ended");
            SORTED_LIST.with(|s| *s.borrow_mut() = None);

            // "insert 0 -1 1 -1 1: a mid far"
            let (ctx, mut program, plain) = program_list(ptr_size, LVS_REPORT);
            let mut results = vec![insert_item(&ctx, &mut program, plain, Some("a"), 0, 0, 0), insert_item(&ctx, &mut program, plain, Some("neg"), u32::MAX, 0, 0), insert_item(&ctx, &mut program, plain, Some("far"), 100, 0, 0)];
            let item = 0x5_2000;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, LVIF_TEXT), (1, 0), (2, 1)] {
                view.set(&mut program, field, value);
            }
            results.push(listview_proc(&ctx, &mut program, plain, 0x104D, 0, item));
            results.push(insert_item(&ctx, &mut program, plain, Some("mid"), 1, 0, 0));
            assert_eq!(results.iter().map(|&r| r as i32).collect::<Vec<_>>(), [0, -1, 1, -1, 1], "{ptr_size}");
            assert_eq!(labels_of(&ctx, plain), ["a", "mid", "far"], "{ptr_size}");
        }
    }

    /// LVSORT's report list of files (lvsort.c until #1048, #712), its
    /// column titles clicked as the real-program test clicked them:
    /// "Name" twice (LVM_SORTITEMS: the callback gets the lParams and
    /// compares the names without case, up and then down), "Size" once
    /// (LVM_SORTITEMSEX: it gets the indexes and reads the sizes back
    /// from the list with LVM_GETITEMTEXT, inside the sort). Each click
    /// is LVN_COLUMNCLICK of its column; the orders are Windows'; the
    /// selection stays on "alpha.exe", whose row alone is highlighted;
    /// the column marked with HDF_SORTUP or HDF_SORTDOWN (HDM_GETITEM,
    /// HDM_SETITEM, the right-aligned "Size" staying so) has the sort
    /// arrow, the other none. Both layouts.
    #[test]
    fn lvsorts_files_sort_by_the_column_clicked_as_on_windows() {
        use crate::win32::gdi::sys_color;
        use crate::win32::header::*;
        const FILES: [(&str, &str); 5] = [("readme.txt", "1200"), ("Zeta.dll", "40"), ("alpha.exe", "99000"), ("Beta.ini", "5"), ("gamma", "640")];
        for ptr_size in [4, 8] {
            let (ctx, mut program, files) = program_list(ptr_size, LVS_REPORT | 0x8);
            // "Name" (150 wide) and "Size" (100, right-aligned).
            for (index, (title, width, fmt)) in [("Name", 150, 0), ("Size", 100, 1)].into_iter().enumerate() {
                program.write_bytes(0x6_0000, &crate::win32::nt6::testing::wide(title)).unwrap();
                let column = 0x5_0000;
                let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
                for (field, value) in [(0, 0x7), (1, fmt), (2, width), (3, 0x6_0000)] {
                    view.set(&mut program, field, value);
                }
                assert_eq!(listview_proc(&ctx, &mut program, files, 0x1061, index as u32, column), index as u32);
            }
            for (i, (name, size)) in FILES.iter().enumerate() {
                assert_eq!(insert_item(&ctx, &mut program, files, Some(name), i as u32, i as u32, 0), i as u32);
                assert_eq!(set_item_text(&ctx, &mut program, files, i as u32, 1, Some(size)), 1);
            }
            set_item_state(&ctx, &mut program, files, 2, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
            ctx.shared.borrow_mut().gui.focus_hwnd = files;
            let header = header_of(&ctx, files);
            SORTED_LIST.with(|s| *s.borrow_mut() = Some((ctx.clone(), files)));

            // The column whose title is clicked at x, as the parent hears.
            let click = |ctx: &ApiContext, program: &mut Program, x: i32| {
                program.take();
                send(ctx, program, header, 0x0201, 0, at(x, 8));
                send(ctx, program, header, 0x0202, 0, at(x, 8));
                let seen = program.take();
                assert_eq!(seen.first(), Some(&Seen(LVN_COLUMNCLICK as i32, -1, if x < 150 { 0 } else { 1 }, None)), "{ptr_size}: {seen:?}");
                seen[0].2 as u32
            };
            // The guest's mark_column: HDM_GETITEMW, the arrows cleared,
            // this column's set, HDM_SETITEMW.
            let mark = |ctx: &ApiContext, program: &mut Program, column: u32, up: bool| {
                for i in 0..2 {
                    let item = 0x7_1000;
                    let hditem = crate::win32::x64::View::new(program, &HDITEM, item);
                    hditem.set(program, 0, HDI_FORMAT);
                    assert_eq!(send(ctx, program, header, 0x120B, i, item), 1, "HDM_GETITEMW");
                    let mut fmt = hditem.get32(program, 5) & !(HDF_SORTUP | HDF_SORTDOWN);
                    if i == column {
                        fmt |= if up { HDF_SORTUP } else { HDF_SORTDOWN };
                    }
                    hditem.set(program, 5, fmt);
                    assert_eq!(send(ctx, program, header, 0x120C, i, item), 1, "HDM_SETITEMW");
                }
            };
            // What the screenshots showed: the selected row alone
            // highlighted, and the arrow beside the marked title alone.
            let look = |ctx: &ApiContext, program: &mut Program, selected: usize, arrows: [u32; 2]| {
                assert_eq!(selection(ctx, program, files), (vec![selected], Some(selected)), "{ptr_size}: the selection stays on its item");
                assert_eq!(labels_of(ctx, files)[selected], "alpha.exe", "{ptr_size}");
                listview_proc(ctx, program, files, 0x000F, 0, 0);
                header_proc(ctx, program, header, 0x000F, 0, 0);
                let (h, r) = (ListFont::of(ctx, files).header_height(), row_height(ctx, files));
                for row in 0..5 {
                    assert_eq!(list_pixel(ctx, files, 4, h + r * row as i32 + 1) == sys_color(13), row == selected, "{ptr_size}: row {row} highlighted");
                }
                let font = ListFont::of(ctx, files);
                for (column, (title, left, right)) in [("Name", 0, 150), ("Size", 150, 250)].into_iter().enumerate() {
                    let fmt = with_header(ctx, header, |hd| hd.items[column].fmt);
                    assert_eq!(fmt, HDF_STRING | arrows[column] | if column == 1 { HDF_RIGHT } else { 0 }, "{ptr_size}: column {column}'s format");
                    // Where the arrow is when there is one.
                    let arrow = title_layout(crate::win32::gfx::Rect::new(left, 0, right, h), HDF_SORTUP | (fmt & HDF_JUSTIFYMASK), font.width(&units(title)), None, 6).2.expect("an arrow's place");
                    // Its rows about the middle (the header's edges are above and below).
                    let middle = arrow.top + arrow.height() / 2;
                    let grey = (middle - 3..middle + 3).flat_map(|y| (arrow.left..arrow.right).map(move |x| (x, y))).filter(|&(x, y)| list_pixel(ctx, header, x, y) == sys_color(16)).count();
                    assert_eq!(grey > 0, arrows[column] != 0, "{ptr_size}: column {column}'s arrow, {grey} pixels");
                }
            };
            let by_name: fn(u32, u32, u32) -> i32 = |a, b, way| {
                let name = |i: u32| units(FILES[i as usize].0);
                way as i32 * crate::win32::collate::nls::compare(&name(a), &name(b), 1) as i32
            };
            // By index: the sizes read back from the list, mid-sort.
            let by_size: fn(u32, u32, u32) -> i32 = |a, b, _| {
                let size = |index: u32| {
                    from_the_callback(|ctx, memory, list| {
                        let (item, buffer) = (0x7_0000, 0x7_1000);
                        let view = crate::win32::x64::View::new(memory, &crate::win32::x64::LVITEM, item);
                        for (field, value) in [(2, 1), (5, buffer), (6, 16)] {
                            view.set(memory, field, value);
                        }
                        listview_proc(ctx, memory, list, 0x1073, index, item);
                        String::from_utf16_lossy(&unicode::read_wstr(memory, buffer)).parse::<i32>().expect("a size")
                    })
                };
                (size(a) - size(b)).signum()
            };

            look(&ctx, &mut program, 2, [0, 0]);
            // "sorted 0 1 1: alpha.exe Beta.ini gamma readme.txt Zeta.dll"
            assert_eq!(click(&ctx, &mut program, 60), 0);
            program.compare = Some(by_name);
            assert_eq!(listview_proc(&ctx, &mut program, files, 0x1030, 1, COMPARE_PROC), 1, "{ptr_size}");
            mark(&ctx, &mut program, 0, true);
            assert_eq!(labels_of(&ctx, files), ["alpha.exe", "Beta.ini", "gamma", "readme.txt", "Zeta.dll"], "{ptr_size}");
            look(&ctx, &mut program, 0, [HDF_SORTUP, 0]);
            // "sorted 0 -1 1: Zeta.dll readme.txt gamma Beta.ini alpha.exe"
            assert_eq!(click(&ctx, &mut program, 60), 0);
            assert_eq!(listview_proc(&ctx, &mut program, files, 0x1030, -1i32 as u32, COMPARE_PROC), 1, "{ptr_size}");
            mark(&ctx, &mut program, 0, false);
            assert_eq!(labels_of(&ctx, files), ["Zeta.dll", "readme.txt", "gamma", "Beta.ini", "alpha.exe"], "{ptr_size}");
            look(&ctx, &mut program, 4, [HDF_SORTDOWN, 0]);
            // "sorted 1 1 1: Beta.ini Zeta.dll gamma readme.txt alpha.exe"
            assert_eq!(click(&ctx, &mut program, 200), 1);
            program.compare = Some(by_size);
            program.compares.clear();
            assert_eq!(listview_proc(&ctx, &mut program, files, 0x1051, files, COMPARE_PROC), 1, "{ptr_size}");
            assert!(program.compares.iter().all(|&(a, b, sort)| a < 5 && b < 5 && sort == files), "{ptr_size}: indexes and lParamSort: {:?}", program.compares);
            mark(&ctx, &mut program, 1, true);
            assert_eq!(labels_of(&ctx, files), ["Beta.ini", "Zeta.dll", "gamma", "readme.txt", "alpha.exe"], "{ptr_size}");
            look(&ctx, &mut program, 4, [0, HDF_SORTUP]);
            SORTED_LIST.with(|s| *s.borrow_mut() = None);
        }
    }

    /// What HEADERS.EXE and HEADERS32.EXE (headers.c until #1048,
    /// #608, #619, #626) are told of their header, line by line, driven
    /// as the real-program test drove it: a SysHeader32 with HDS_BUTTONS
    /// | HDS_FILTERBAR | HDS_CHECKBOXES | HDS_OVERFLOW in a 360 x 220
    /// window at (40, 40), "Name" (120, a ticked checkbox, the string
    /// filter "abc"), "Size" (100, the number filter 42), "Date" (90, a
    /// split button, a date filter) and "More" (80, past the right). The
    /// comments quote the guest's lines. Both layouts.
    #[test]
    fn headers_guests_header_tells_its_parent_what_windows_does() {
        use crate::win32::gfx::Rect;
        use crate::win32::header::*;
        use crate::win32::nt6::testing::wide;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            user::destroy_window(&ctx, &mut program, list);
            {
                let mut shared = ctx.shared.borrow_mut();
                let window = shared.gui.window_mut(PARENT).unwrap();
                (window.x, window.y, window.width, window.height) = (40, 40, 360, 220);
            }
            let params = user::CreateParams { class: "SysHeader32".into(), style: 0x4000_0000 | HDS_BUTTONS | HDS_FILTERBAR | HDS_CHECKBOXES | HDS_OVERFLOW, parent: PARENT, ..Default::default() };
            let header = user::create_window(&ctx, &mut program, params);
            assert_ne!(header, 0);
            // "header 36": HDM_LAYOUT in the window's client.
            let (layout, pos, rect) = (0x7_3000, 0x7_3100, 0x7_3200);
            let _ = crate::win32::gdi::write_rect(&mut program, rect, Rect::new(0, 0, 360, 220));
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::CBT_CREATEWND, layout);
            view.set(&mut program, 0, rect);
            view.set(&mut program, 1, pos);
            assert_eq!(send(&ctx, &mut program, header, HDM_LAYOUT, 0, layout), 1);
            let wp = crate::win32::x64::View::new(&program, &crate::win32::x64::WINDOWPOS, pos);
            let placed: Vec<i32> = (2..6).map(|field| wp.get32(&mut program, field) as i32).collect();
            assert_eq!(placed, [0, 0, 360, 36], "{ptr_size}: twice the titles' 18");
            user::set_window_pos(&ctx, &mut program, header, 0, 0, 0, 360, 36, 0x4 | 0x40);
            // The items, as HDM_INSERTITEM takes them with their filters.
            let (item, filter, text, date) = (0x7_1000, 0x7_1100, 0x7_1200, 0x7_1400);
            let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
            let text_filter = crate::win32::x64::View::new(&program, &crate::win32::x64::Layout::new(&[crate::win32::x64::F::P, crate::win32::x64::F::D]), filter);
            let (name, size, more) = (0x7_1500, 0x7_1600, 0x7_1700);
            program.write_bytes(name, &wide("abc")).unwrap();
            let _ = program.write_u32(size, 42);
            put_st(&mut program, date, [2026, 12, 4, 17, 0, 0, 0, 0]);
            for (index, (title, width, fmt, kind, value)) in [
                ("Name", 120, HDF_STRING | HDF_CHECKBOX | HDF_CHECKED, HDFT_ISSTRING, filter),
                ("Size", 100, HDF_STRING | HDF_RIGHT, HDFT_ISNUMBER, size),
                ("Date", 90, HDF_STRING | HDF_SPLITBUTTON, HDFT_ISDATE, date),
                ("More", 80, HDF_STRING, HDFT_ISSTRING | HDFT_HASNOVALUE, 0),
            ]
            .into_iter()
            .enumerate()
            {
                program.write_bytes(more, &wide(title)).unwrap();
                text_filter.set(&mut program, 0, name);
                text_filter.set(&mut program, 1, 64);
                for (field, set) in [(0, HDI_TEXT | HDI_WIDTH | HDI_FORMAT | HDI_FILTER), (1, width), (2, more), (5, fmt), (9, kind), (10, value)] {
                    hditem.set(&mut program, field, set);
                }
                assert_eq!(send(&ctx, &mut program, header, HDM_INSERTITEMW, index as u32, item), index as u32, "{ptr_size}");
            }
            // An item's filter and format, as the guest's say_filter reads them.
            let read = |program: &mut Program, index: u32| -> (u32, u32, String) {
                program.write_bytes(text, &[0u8; 128]).unwrap();
                text_filter.set(program, 0, text);
                text_filter.set(program, 1, 64);
                for (field, set) in [(0, HDI_FILTER | HDI_FORMAT), (9, 0), (10, filter)] {
                    hditem.set(program, field, set);
                }
                assert_eq!(send(&ctx, program, header, HDM_GETITEMW, index, item), 1);
                let (fmt, kind) = (hditem.get32(program, 5), hditem.get32(program, 9));
                let value = match kind & 0xF {
                    HDFT_ISNUMBER => (program.read_u32(filter).unwrap() as i32).to_string(),
                    HDFT_ISDATE => {
                        hditem.set(program, 10, text);
                        send(&ctx, program, header, HDM_GETITEMW, index, item);
                        let st = get_st(program, text);
                        format!("{}-{:02}-{:02} {}", st[0], st[1], st[3], st[2])
                    }
                    _ => crate::win32::nt6::read_text(program, text, true),
                };
                (fmt, kind, value)
            };
            assert_eq!(read(&mut program, 0), (HDF_STRING | HDF_CHECKBOX | HDF_CHECKED, HDFT_ISSTRING, "abc".into()), "{ptr_size}");
            assert_eq!(read(&mut program, 2).2, "2026-12-17 4", "{ptr_size}");
            // "keep 1000", "timeout 1000": 0 changes nothing.
            assert_eq!(send(&ctx, &mut program, header, HDM_SETFILTERCHANGETIMEOUT, 0, 0), 1000, "{ptr_size}: keep");
            assert_eq!(send(&ctx, &mut program, header, HDM_SETFILTERCHANGETIMEOUT, 0, 300), 1000, "{ptr_size}: timeout");
            // "dropdownrect 294 0 310 18", "overflowrect 1 384 40 400".
            let r = 0x7_3300;
            assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMDROPDOWNRECT, 2, r), 1, "{ptr_size}");
            assert_eq!(crate::win32::gdi::read_rect(&mut program, r), Some(Rect::new(294, 0, 310, 18)), "{ptr_size}: the drop-down part");
            assert_eq!(send(&ctx, &mut program, header, HDM_GETOVERFLOWRECT, 0, r), 1, "{ptr_size}");
            assert_eq!(crate::win32::gdi::read_rect(&mut program, r), Some(Rect::new(384, 40, 400, 58)), "{ptr_size}: the overflow button, on the screen");
            // What the first screenshot showed: the checkbox ticked,
            // "abc" in the first filter, a funnel on the second's button,
            // the date in the third, the chevron; no drop-down arrow.
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert!(dark_pixels(&ctx, header, Rect::new(6, 4, 15, 13)) >= 10, "{ptr_size}: the checkbox ticked at first");
            assert!(dark_pixels(&ctx, header, Rect::new(6, 22, 100, 34)) >= 10, "{ptr_size}: \"abc\" in the first filter");
            assert!(dark_pixels(&ctx, header, Rect::new(206, 22, 218, 34)) >= 10, "{ptr_size}: the funnel on the second's button");
            assert!(dark_pixels(&ctx, header, Rect::new(222, 22, 294, 34)) >= 10, "{ptr_size}: the date in the third filter");
            assert!(dark_pixels(&ctx, header, Rect::new(346, 3, 358, 15)) >= 10, "{ptr_size}: the overflow button's chevron");
            assert_eq!(dark_pixels(&ctx, header, Rect::new(296, 3, 309, 15)), 0, "{ptr_size}: no drop-down arrow");
            program.take();

            // The checkbox clicked: "stateicon 0 16576", no "click"; the
            // program unticks it (HDM_SETITEM).
            // (Not NM_RELEASEDCAPTURE nor NM_CUSTOMDRAW, which the program
            // lets by.)
            let click = |ctx: &ApiContext, program: &mut Program, x: i32, y: i32| {
                send(ctx, program, header, 0x0201, 0, at(x, y));
                send(ctx, program, header, 0x0202, 0, at(x, y));
                program.take().into_iter().filter(|s| s.0 != -16 && s.0 != -12).collect::<Vec<_>>()
            };
            let set_format = |program: &mut Program, fmt: u32| {
                hditem.set(program, 0, HDI_FORMAT);
                hditem.set(program, 5, fmt);
                assert_eq!(send(&ctx, program, header, HDM_SETITEMW, 0, item), 1);
                program.take();
            };
            assert_eq!(click(&ctx, &mut program, 10, 8), vec![Seen(N_ITEMSTATEICONCLICK, 0, 16576, None)], "{ptr_size}");
            set_format(&mut program, HDF_STRING | HDF_CHECKBOX);
            // The first filter typed: "begin 0", "change 0 0 xy", "end 0".
            assert_eq!(click(&ctx, &mut program, 60, 27), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None)], "{ptr_size}");
            let edit = with_header(&ctx, header, |hd| hd.filter_edit).expect("an edit").hwnd;
            type_into(&ctx, edit, "xy");
            send(&ctx, &mut program, edit, 0x0100, 0x0D, 0);
            assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
            assert_eq!(read(&mut program, 0), (HDF_STRING | HDF_CHECKBOX, HDFT_ISSTRING, "xy".into()), "{ptr_size}: change 0 0 xy");
            // The second's button: "button 1 204 18 220", answered TRUE:
            // "change 1 1 42".
            program.answers.insert(N_FILTERBTNCLICK, 1);
            assert_eq!(click(&ctx, &mut program, 212, 27), vec![Seen(N_FILTERBTNCLICK, 1, 204, Some("204 18 220 36".into())), Seen(N_FILTERCHANGE, 1, -1, None)], "{ptr_size}");
            assert_eq!(read(&mut program, 1), (HDF_STRING | HDF_RIGHT, HDFT_ISNUMBER, "42".into()), "{ptr_size}: change 1 1 42");
            // The third's date picker: "01", "05", "2027", Enter:
            // "change 2 2 2027-01-05 2" (a Tuesday).
            assert_eq!(click(&ctx, &mut program, 260, 27), vec![Seen(N_BEGINFILTEREDIT, 2, -1, None)], "{ptr_size}");
            let picker = with_header(&ctx, header, |hd| hd.filter_edit).expect("a picker").hwnd;
            for ch in "01052027".chars() {
                send(&ctx, &mut program, picker, 0x0102, ch as u32, 0);
            }
            send(&ctx, &mut program, picker, 0x0100, 0x0D, 0);
            assert_eq!(program.take().last(), Some(&Seen(N_ENDFILTEREDIT, 2, -1, None)), "{ptr_size}");
            assert_eq!(read(&mut program, 2), (HDF_STRING | HDF_SPLITBUTTON, HDFT_ISDATE, "2027-01-05 2".into()), "{ptr_size}");
            // The pointer on "Date": its drop-down arrow, the checkbox
            // clear, "xy" in the filter (the second screenshot).
            send(&ctx, &mut program, header, 0x0200, 0, at(300, 8));
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert!(dark_pixels(&ctx, header, Rect::new(296, 3, 309, 15)) >= 6, "{ptr_size}: the drop-down arrow");
            assert_eq!(dark_pixels(&ctx, header, Rect::new(6, 4, 15, 13)), 0, "{ptr_size}: the checkbox cleared");
            assert!(dark_pixels(&ctx, header, Rect::new(6, 22, 100, 34)) >= 5, "{ptr_size}: \"xy\" in the first filter");
            // "dropdown 2", "overflow 3" (the program gives that item
            // and the header the focus).
            assert_eq!(click(&ctx, &mut program, 300, 8), vec![Seen(N_DROPDOWN, 2, -1, None)], "{ptr_size}");
            assert_eq!(click(&ctx, &mut program, 352, 8), vec![Seen(N_OVERFLOWCLICK, 3, -1, None)], "{ptr_size}");
            assert_eq!(send(&ctx, &mut program, header, HDM_SETFOCUSEDITEM, 0, 3), 1);
            user::set_focus(&ctx, &mut program, header);
            program.take();
            // "key 3 37", "key 2 37", "key 1 37", then Space on the first:
            // "key 0 32", "stateicon 0 16448" (the program ticks it
            // again), and Escape: "key 0 27".
            for vk in [0x25, 0x25, 0x25, 0x20] {
                send(&ctx, &mut program, header, 0x0100, vk, 0);
            }
            assert_eq!(
                program.take(),
                vec![Seen(N_ITEMKEYDOWN, 3, 37, None), Seen(N_ITEMKEYDOWN, 2, 37, None), Seen(N_ITEMKEYDOWN, 1, 37, None), Seen(N_ITEMKEYDOWN, 0, 32, None), Seen(N_ITEMSTATEICONCLICK, 0, 16448, None)],
                "{ptr_size}"
            );
            set_format(&mut program, HDF_STRING | HDF_CHECKBOX | HDF_CHECKED);
            // The last screenshot: ticked again, the focus rectangle on
            // the first item, left of its checkbox.
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert!(dark_pixels(&ctx, header, Rect::new(6, 4, 15, 13)) >= 10, "{ptr_size}: the checkbox ticked by Space");
            assert!(dark_pixels(&ctx, header, Rect::new(3, 3, 4, 15)) >= 3, "{ptr_size}: the focus rectangle");
            program.take();
            send(&ctx, &mut program, header, 0x0100, 0x1B, 0);
            assert_eq!(program.take(), vec![Seen(N_ITEMKEYDOWN, 0, 27, None)], "{ptr_size}");
            // "final 0 16576 xy".
            assert_eq!(read(&mut program, 0), (16576, HDFT_ISSTRING, "xy".into()), "{ptr_size}");
        }
    }

    /// HEADERS.EXE's list view (headers.c until #1048, #636): a report
    /// list with LVS_EX_CHECKBOXES, "File" (150), "one" and "two", whose
    /// header has HDS_CHECKBOXES and HDF_CHECKBOX on its title. The
    /// title's checkbox clicked: the list keeps the click (no
    /// "liststate": HDN_ITEMSTATEICONCLICK is not handed on), ticks both
    /// items ("listitem 0", "listitem 1": LVN_ITEMCHANGED to state image
    /// 2) and the checkbox ("listheader 16576"); "listchecked 2".
    /// "editfilter 1": HDM_EDITFILTER on that header, which has no
    /// filter row. Both layouts.
    #[test]
    fn headers_guests_list_ticks_every_item_from_its_headers_checkbox() {
        use crate::win32::header::*;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
            fill(&ctx, &mut program, list, &[("File", 150)], &["one", "two"]);
            let header = listview_proc(&ctx, &mut program, list, 0x101F, 0, 0);
            assert_eq!(header, header_of(&ctx, list));
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= HDS_CHECKBOXES;
            let item = 0x7_1000;
            let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
            hditem.set(&mut program, 0, HDI_FORMAT);
            assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMW, 0, item), 1);
            let fmt = hditem.get32(&mut program, 5);
            hditem.set(&mut program, 5, fmt | HDF_CHECKBOX);
            assert_eq!(send(&ctx, &mut program, header, HDM_SETITEMW, 0, item), 1);
            assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 0, 0), 1, "{ptr_size}: editfilter 1");
            user::set_focus(&ctx, &mut program, PARENT);
            assert_eq!(with_header(&ctx, header, |hd| hd.filter_edit.is_some()), false, "{ptr_size}: the edit goes with the focus");
            // Not ticked at first (the first screenshot).
            let states = |program: &mut Program| (0..2).map(|i| listview_proc(&ctx, program, list, 0x102C, i, LVIS_STATEIMAGEMASK) >> 12).collect::<Vec<_>>();
            assert_eq!(states(&mut program), [1, 1], "{ptr_size}");
            program.seen.clear();
            // The click at the window's (10, 88): the header's (10, 8).
            send(&ctx, &mut program, header, 0x0201, 0, at(10, 8));
            send(&ctx, &mut program, header, 0x0202, 0, at(10, 8));
            let ticked: Vec<i32> = program.seen.iter().filter(|s| s.0 == LVN_ITEMCHANGED as i32).map(|s| s.1).collect();
            assert_eq!(ticked, [0, 1], "{ptr_size}: listitem 0, listitem 1");
            assert!(program.seen.iter().all(|s| s.0 != N_ITEMSTATEICONCLICK), "{ptr_size}: no liststate: {:?}", program.seen);
            assert_eq!(states(&mut program), [2, 2], "{ptr_size}: listchecked 2");
            hditem.set(&mut program, 0, HDI_FORMAT);
            assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMW, 0, item), 1);
            assert_eq!(hditem.get32(&mut program, 5), 16576, "{ptr_size}: listheader 16576");
        }
    }

    /// LVDRAG.EXE's list (lvdrag.c until #1048): a report view, one
    /// column 200 wide, its four files.
    fn lvdrag_list(ptr_size: u32, style: u32) -> (ApiContext, Program, u32) {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | 0x8 | style);
        fill(&ctx, &mut program, list, &[("Name", 200)], &["alpha.txt", "beta.txt", "gamma.txt", "delta.txt"]);
        program.take();
        (ctx, program, list)
    }

    /// A button pressed at the list's (x, y) with `keys` held, the
    /// pointer then moved through `moves` and the button let go at the
    /// last: what the parent was told (but selection changes), by code
    /// and item.
    fn lvdrag_drag(ctx: &ApiContext, program: &mut Program, list: u32, right: bool, (x, y): (i32, i32), moves: &[(i32, i32)], keys: u32) -> Vec<(i32, i32)> {
        use crate::win32::RawInput;
        program.host = true;
        {
            let mut shared = ctx.shared.borrow_mut();
            let (sx, sy) = user::client_screen_origin(&shared.gui, list);
            shared.gui.keys[1 + usize::from(right)] = 0x80;
            shared.gui.keys[0x11] = if keys & MK_CONTROL != 0 { 0x80 } else { 0 };
            for &(mx, my) in moves {
                shared.gui.push_input(RawInput::Move { x: sx + mx, y: sy + my });
            }
            let last = moves.last().copied().unwrap_or((x, y));
            shared.gui.push_input(RawInput::Button { x: sx + last.0, y: sy + last.1, button: u8::from(right), down: false });
        }
        send(ctx, program, list, if right { 0x0204 } else { 0x0201 }, if right { 2 } else { 1 } | keys, at(x, y));
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.input.clear();
        shared.gui.keys[1 + usize::from(right)] = 0;
        shared.gui.keys[0x11] = 0;
        drop(shared);
        program.take().into_iter().map(|s| (s.0, s.1)).collect()
    }

    /// What `LVDRAG.EXE begindrag` (lvdrag.c until #1048, #741, #743)
    /// tells of its list, driven as the real-program test drove it; the
    /// comments quote its lines. An item clicked, one added with Ctrl, a
    /// range with Shift, one more with Ctrl; a press on a selected item
    /// dragged is LVN_BEGINDRAG there with all three kept and no click; a
    /// click on another selects it alone; the right button dragged is
    /// LVN_BEGINRDRAG, let go at once NM_RCLICK. Both layouts.
    #[test]
    fn lvdrags_clicks_and_drags_are_told_as_on_windows() {
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = lvdrag_list(ptr_size, 0);
            let middle = |program: &mut Program, index: usize| {
                let bounds = item_rects(&ctx, program, list, index).unwrap().bounds;
                (40, (bounds.top + bounds.bottom) / 2)
            };
            let click = |program: &mut Program, index: usize, keys: u32| {
                let point = middle(program, index);
                let told = lvdrag_drag(&ctx, program, list, false, point, &[], keys);
                (told, selection(&ctx, program, list).0)
            };
            let click_of = |index: i32| vec![(NM_CLICK as i32, index)];
            // "click item 0 selected 0", "click item 2 selected 0,2",
            // "click item 3 selected 2,3", "click item 0 selected 0,2,3".
            assert_eq!(click(&mut program, 0, 0), (click_of(0), vec![0]), "{ptr_size}");
            assert_eq!(click(&mut program, 2, MK_CONTROL), (click_of(2), vec![0, 2]), "{ptr_size}");
            assert_eq!(click(&mut program, 3, MK_SHIFT), (click_of(3), vec![2, 3]), "{ptr_size}");
            assert_eq!(click(&mut program, 0, MK_CONTROL), (click_of(0), vec![0, 2, 3]), "{ptr_size}");
            // "begindrag item 2 at 40,Y selected 0,2,3": pressed on the
            // selected item 2 and dragged 30 pixels; no click after it.
            let (x, y) = middle(&mut program, 2);
            program.host = true;
            {
                use crate::win32::RawInput;
                let mut shared = ctx.shared.borrow_mut();
                let (sx, sy) = user::client_screen_origin(&shared.gui, list);
                shared.gui.keys[1] = 0x80;
                for (mx, my) in [(50, y), (70, y + 10)] {
                    shared.gui.push_input(RawInput::Move { x: sx + mx, y: sy + my });
                }
                shared.gui.push_input(RawInput::Button { x: sx + 70, y: sy + y + 10, button: 0, down: false });
            }
            send(&ctx, &mut program, list, 0x0201, 1, at(x, y));
            assert_eq!(program.take(), vec![Seen(LVN_BEGINDRAG as i32, 2, 0, Some(format!("{x} {y}")))], "{ptr_size}: ptAction where it was pressed");
            assert_eq!(selection(&ctx, &mut program, list).0, vec![0, 2, 3], "{ptr_size}: every selected item kept");
            ctx.shared.borrow_mut().gui.input.clear();
            ctx.shared.borrow_mut().gui.keys[1] = 0;
            // "click item 1 selected 1".
            assert_eq!(click(&mut program, 1, 0), (click_of(1), vec![1]), "{ptr_size}");
            // "beginrdrag item 3 at 40,Y selected 3".
            let point = middle(&mut program, 3);
            assert_eq!(lvdrag_drag(&ctx, &mut program, list, true, point, &[(60, point.1)], 0), vec![(LVN_BEGINRDRAG as i32, 3)], "{ptr_size}");
            assert_eq!(selection(&ctx, &mut program, list).0, vec![3], "{ptr_size}");
            // "rclick item 0 selected 0".
            let point = middle(&mut program, 0);
            assert_eq!(lvdrag_drag(&ctx, &mut program, list, true, point, &[], 0), vec![(crate::win32::header::NM_RCLICK as i32, 0)], "{ptr_size}");
            assert_eq!(selection(&ctx, &mut program, list).0, vec![0], "{ptr_size}");
            assert_eq!(program.waits, 0, "{ptr_size}: never waited");
        }
    }

    /// `LVDRAG.EXE begindrag`'s marquee and paging keys (#764) and the
    /// press right of a label (#776), as the real-program tests drove
    /// them; the comments quote the guest's lines. Both layouts.
    #[test]
    fn lvdrags_marquee_and_page_keys_select_as_on_windows() {
        const MARQUEEBEGIN: i32 = -156;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = lvdrag_list(ptr_size, 0);
            let middle = |program: &mut Program, index: usize| {
                let bounds = item_rects(&ctx, program, list, index).unwrap().bounds;
                (bounds.top + bounds.bottom) / 2
            };
            let rows: Vec<i32> = (0..4).map(|i| middle(&mut program, i)).collect();
            // Under the four rows: no item.
            let below = 150;
            assert_eq!(lvdrag_drag(&ctx, &mut program, list, false, (40, rows[0]), &[], 0), vec![(NM_CLICK as i32, 0)], "{ptr_size}: click item 0");
            // "marquee", "count 3 selected 1,2,3 focused 0": pressed
            // under the rows, dragged up into row 1.
            let told = lvdrag_drag(&ctx, &mut program, list, false, (40, below), &[(45, below - 10), (50, 120), (60, rows[1])], 0);
            assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [MARQUEEBEGIN], "{ptr_size}: a marquee is no click");
            assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 3], Some(0)), "{ptr_size}");
            // "marquee", "count 1 selected 1 focused 0": with Ctrl, up
            // into row 2: 2 and 3 toggle.
            let told = lvdrag_drag(&ctx, &mut program, list, false, (40, below), &[(45, below - 10), (60, rows[2])], MK_CONTROL);
            assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [MARQUEEBEGIN], "{ptr_size}");
            assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(0)), "{ptr_size}");
            // Home, PgDn: "count 1 selected 3 focused 3"; Shift+PgUp:
            // "count 4 selected 0,1,2,3 focused 0".
            program.host = false;
            key(&ctx, &mut program, list, 0x24, false, false);
            key(&ctx, &mut program, list, 0x22, false, false);
            assert_eq!(selection(&ctx, &mut program, list), (vec![3], Some(3)), "{ptr_size}");
            key(&ctx, &mut program, list, 0x21, true, false);
            assert_eq!(selection(&ctx, &mut program, list), (vec![0, 1, 2, 3], Some(0)), "{ptr_size}");

            // #776: "click item 1 selected 1"; right of "alpha.txt", in
            // its column: "click item -1 selected", "count 0 selected".
            let (ctx, mut program, list) = lvdrag_list(ptr_size, 0);
            assert_eq!(lvdrag_drag(&ctx, &mut program, list, false, (40, rows[1]), &[], 0), vec![(NM_CLICK as i32, 1)], "{ptr_size}");
            assert_eq!(selection(&ctx, &mut program, list).0, vec![1], "{ptr_size}");
            assert_eq!(lvdrag_drag(&ctx, &mut program, list, false, (150, rows[0]), &[], 0), vec![(NM_CLICK as i32, -1)], "{ptr_size}");
            assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new(), "{ptr_size}");
            // "marquee", "count 3 selected 0,1,2": pressed there and
            // dragged down into row 2; no drag of an item.
            let told = lvdrag_drag(&ctx, &mut program, list, false, (150, rows[0]), &[(152, rows[0] + 6), (155, rows[1]), (160, rows[2])], 0);
            assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [MARQUEEBEGIN], "{ptr_size}: no LVN_BEGINDRAG");
            assert_eq!(selection(&ctx, &mut program, list).0, vec![0, 1, 2], "{ptr_size}");
            assert_eq!(program.waits, 0, "{ptr_size}: never waited");
        }
    }

    /// `LVDRAG.EXE virtual` (lvdrag.c until #1048, #765): a virtual
    /// list of 100 million rows, as the real-program test drove it; the
    /// comments quote the guest's lines ("all": LVN_ITEMCHANGED of row
    /// -1, "od": LVN_ODSTATECHANGED, each with uNewState and uOldState).
    /// Both layouts.
    #[test]
    fn lvdrags_virtual_list_selects_ranges_and_all_rows_as_on_windows() {
        const ROWS: u32 = 100_000_000;
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | 0x8 | LVS_OWNERDATA);
            fill(&ctx, &mut program, list, &[("Name", 200)], &[]);
            listview_proc(&ctx, &mut program, list, 0x102F, ROWS, 0);
            let changes = |program: &mut Program| core::mem::take(&mut program.seen).into_iter().filter(|s| (s.0 == -101 && s.1 == -1) || s.0 == -115).collect::<Vec<_>>();
            let all = |new: u32, old: u32| Seen(-101, -1, 0, Some(format!("{new} {old}")));
            let od = |from: i32, to: i32| Seen(-115, from, to, Some("2 0".into()));
            // "click item 2 selected 2".
            press(&ctx, &mut program, list, 2, 0);
            assert_eq!(selected_ranges(&ctx, list), [(2, 3)], "{ptr_size}");
            program.seen.clear();
            // Shift+End: "all new 0 old 2", "od 2..99999999 new 2 old 0",
            // "count 99999998 selected 2,3,... focused 99999999".
            key(&ctx, &mut program, list, 0x23, true, false);
            assert_eq!(changes(&mut program), [all(0, 2), od(2, 99_999_999)], "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 99_999_998, "{ptr_size}");
            assert_eq!(selected_ranges(&ctx, list), [(2, ROWS as usize)], "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 99_999_999, "{ptr_size}: focused");
            // Ctrl+A (the program's LVM_SETITEMSTATE(-1)): "all new 2 old
            // 0", "count 100000000 selected 0,1,... focused 99999999".
            assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_SELECTED, LVIS_SELECTED), 1);
            assert_eq!(changes(&mut program), [all(2, 0)], "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), ROWS, "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 99_999_999, "{ptr_size}: focused still");
            // Home, then Shift+click on row 3: "all new 0 old 2", "od
            // 0..3 new 2 old 0", "count 4 selected 0,1,2,3 focused 3".
            key(&ctx, &mut program, list, 0x24, false, false);
            program.seen.clear();
            press(&ctx, &mut program, list, 3, MK_SHIFT);
            assert_eq!(changes(&mut program), [all(0, 2), od(0, 3)], "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 4, "{ptr_size}");
            assert_eq!(selected_ranges(&ctx, list), [(0, 4)], "{ptr_size}");
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 3, "{ptr_size}: focused");
        }
    }

    /// A property sheet's pages as a program has them: memory whose
    /// calls of `PAGE_PROC` (the pages' procedure) write down each PSN_*
    /// notification as PSHEET.EXE does ("setactive N", "killactive N",
    /// "apply N LPARAM", ...), N the page's number; page `refuses`'s
    /// second PSN_KILLACTIVE is refused ("refused N": DWLP_MSGRESULT
    /// TRUE).
    struct Pages {
        memory: Sparse,
        ctx: ApiContext,
        told: Vec<String>,
        refuses: u32,
        killed: u32,
    }

    const PAGE_PROC: u32 = 0x40_5000;

    impl GuestMemory for Pages {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            assert_eq!(func, PAGE_PROC);
            let (page, msg, lparam) = (args[0], args[1], args[3]);
            if msg != WM_NOTIFY {
                return Some(0);
            }
            let view = crate::win32::x64::View::new(&self.memory, &crate::win32::x64::PSHNOTIFY, lparam);
            let (code, param) = (view.get32(self, 2), view.get32(self, 3));
            let n = page - 0x600;
            let word = match code {
                PSN_SETACTIVE => "setactive",
                PSN_KILLACTIVE => "killactive",
                PSN_APPLY => "apply",
                PSN_RESET => "reset",
                PSN_QUERYCANCEL => "querycancel",
                _ => return Some(0),
            };
            self.told.push(if code == PSN_APPLY { format!("{word} {n} {param}") } else { format!("{word} {n}") });
            if code == PSN_KILLACTIVE && n == self.refuses {
                self.killed += 1;
                if self.killed == 2 {
                    self.told.push(format!("refused {n}"));
                    controls::set_msg_result(&self.ctx, page, 1);
                }
            }
            Some(1)
        }
    }

    /// The pages of `sheet_with_tabs` given the program's procedure.
    fn pages_of(ctx: &ApiContext) -> Pages {
        for page in 0x601..=0x603 {
            ctx.shared.borrow_mut().gui.window_mut(page).unwrap().wndproc = PAGE_PROC;
        }
        Pages { memory: Sparse::default(), ctx: ctx.clone(), told: Vec::new(), refuses: 1, killed: 0 }
    }

    /// What PSHEET.EXE and PSHEET32.EXE (psheet.c until #1048, #732)
    /// print of their property sheet's pages, in order, driven as the
    /// real-program test drove it (the comments quote the lines; the
    /// guest's page 4, added with PSM_ADDPAGE, is the third page here):
    /// Ctrl+Tab and Ctrl+PgDn (PSM_SETCURSEL of the next page, as
    /// `controls`' sheet keys send it) ask the page shown to let go and
    /// activate the next; PSM_CHANGED enables Apply; a tab clicked asks
    /// (TCN_SELCHANGING) and shows its page (TCN_SELCHANGE); a page that
    /// refuses PSN_KILLACTIVE keeps the sheet and the tab on it; OK asks
    /// the page shown, then PSN_APPLY with lParam TRUE goes to every page
    /// made, and the sheet ends with 1.
    #[test]
    fn psheets_pages_are_told_in_windows_order() {
        let ctx = ApiContext::default();
        let mut setup = Sparse::default();
        let sheet = sheet_with_tabs(&ctx, &mut setup);
        let mut pages = pages_of(&ctx);
        let current = |ctx: &ApiContext| (sheet_state(ctx, sheet).current, crate::win32::tabs::current_tab(ctx, 0x510));
        let apply_enabled = |ctx: &ApiContext| !ctx.shared.borrow().gui.window(0x522).unwrap().disabled;
        let told = |pages: &mut Pages| core::mem::take(&mut pages.told);
        // "tabshown 1", "applyenabled 0", "setactive 1".
        assert!(ctx.shared.borrow().gui.window(0x510).unwrap().visible);
        assert!(!apply_enabled(&ctx));
        sheet_proc(&ctx, &mut pages, sheet, 0x465, 0, 0);
        assert_eq!(told(&mut pages), ["setactive 1"]);
        // Ctrl+Tab: "killactive 1", "setactive 2"; page 2's PSM_CHANGED:
        // "applyenabled 1".
        sheet_proc(&ctx, &mut pages, sheet, 0x465, 1, 0);
        assert_eq!(told(&mut pages), ["killactive 1", "setactive 2"]);
        sheet_proc(&ctx, &mut pages, sheet, 0x468, 0x602, 0);
        assert!(apply_enabled(&ctx));
        // Ctrl+PgDn: "killactive 2", "setactive 4" (the last page).
        sheet_proc(&ctx, &mut pages, sheet, 0x465, 2, 0);
        assert_eq!(told(&mut pages), ["killactive 2", "setactive 3"]);
        assert_eq!(current(&ctx), (2, 2));
        // The first tab clicked: "killactive 4", "setactive 1".
        crate::win32::tabs::select_tab(&ctx, 0x510, 0);
        let nmhdr = 0x3_0000;
        let view = crate::win32::x64::View::new(&pages.memory, &crate::win32::x64::NMHDR, nmhdr);
        for (field, value) in [(0, 0x510), (1, ID_TABS), (2, TCN_SELCHANGING)] {
            view.set(&mut pages, field, value);
        }
        sheet_proc(&ctx, &mut pages, sheet, WM_NOTIFY, ID_TABS, nmhdr);
        assert_eq!(controls::msg_result(&ctx, sheet), 0, "the page lets go");
        view.set(&mut pages, 2, TCN_SELCHANGE);
        sheet_proc(&ctx, &mut pages, sheet, WM_NOTIFY, ID_TABS, nmhdr);
        assert_eq!(told(&mut pages), ["killactive 3", "setactive 1"]);
        assert_eq!(current(&ctx), (0, 0));
        // Ctrl+Tab refused: "killactive 1", "refused 1"; page 1 and its
        // tab stay.
        sheet_proc(&ctx, &mut pages, sheet, 0x465, 1, 0);
        assert_eq!(told(&mut pages), ["killactive 1", "refused 1"]);
        assert_eq!(controls::msg_result(&ctx, sheet), 0, "PSM_SETCURSEL: FALSE");
        assert_eq!(current(&ctx), (0, 0));
        assert!(ctx.shared.borrow().gui.window(0x601).unwrap().visible);
        // Enter (OK): "killactive 1", "apply 1 1", "apply 2 1", "apply 4
        // 1", "result 1".
        sheet_proc(&ctx, &mut pages, sheet, WM_COMMAND, IDOK, 0);
        assert_eq!(told(&mut pages), ["killactive 1", "apply 1 1", "apply 2 1", "apply 3 1"]);
        assert_eq!(ctx.shared.borrow().gui.window(sheet).unwrap().dlg_result, Some(1), "result 1");
        assert!(!apply_enabled(&ctx), "applied: nothing is changed");

        // A page never made (its tab never shown) hears no PSN_APPLY;
        // Apply (not OK) is lParam FALSE and ends nothing.
        let ctx = ApiContext::default();
        let sheet = sheet_with_tabs(&ctx, &mut setup);
        let mut pages = pages_of(&ctx);
        ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.get_mut(&sheet).unwrap().pages[1].hwnd = 0;
        sheet_proc(&ctx, &mut pages, sheet, 0x465, 0, 0);
        sheet_proc(&ctx, &mut pages, sheet, WM_COMMAND, ID_APPLY, 0);
        assert_eq!(told(&mut pages), ["setactive 1", "killactive 1", "apply 1 0", "apply 3 0"]);
        assert_eq!(ctx.shared.borrow().gui.window(sheet).unwrap().dlg_result, None);
    }

    /// PSHEET's tab icons (#766): page 1's (PSP_USEHICON, blue), page
    /// 2's (PSP_USEICONID, red) and the added page's (a copy of the
    /// blue): "tabimage 0 0", "tabimage 1 1", "tabimage 2 2", "tabimages
    /// 3" (TCM_GETITEM's iImage of each tab; ImageList_GetImageCount of
    /// TCM_GETIMAGELIST's list), each drawn in its own tab.
    #[test]
    fn psheets_tabs_each_show_their_pages_icon() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let (blue, red) = (0x1020E0, 0xE01010);
        let icon = |colour: u32| Some(crate::win32::icon::IconImage { width: 16, height: 16, pixels: vec![Some(colour); 256] });
        let sheet = sheet_with_tab_icons(&ctx, &mut memory, [icon(blue), icon(red), icon(blue)]);
        let (list, images) = crate::win32::tabs::tab_images(&ctx, 0x510);
        assert_eq!(images, vec![0, 1, 2]);
        assert_eq!(tab_proc(&ctx, &mut memory, 0x510, 0x1302, 0, 0), list, "TCM_GETIMAGELIST");
        assert_eq!(ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&list).map(|l| l.images.len()), Some(3), "tabimages 3");
        tab_proc(&ctx, &mut memory, 0x510, 0x000F, 0, 0);
        let rects = crate::win32::tabs::tab_rects(&ctx, 0x510);
        let count = |tab: usize, colour: u32| {
            let mut shared = ctx.shared.borrow_mut();
            let (ox, oy) = user::with_painter(&mut shared, 0x510, true, |p| (p.ox, p.oy)).unwrap();
            let surface = shared.gdi.surfaces.get(&sheet).unwrap();
            let r = rects[tab];
            (r.left..r.right).flat_map(|x| (r.top..r.bottom).map(move |y| (x, y))).filter(|&(x, y)| surface.get(x + ox, y + oy) == Some(colour)).count()
        };
        assert!(count(0, blue) >= 200, "page 1's icon in its tab");
        assert!(count(1, red) >= 200, "page 2's icon in the next tab");
        assert_eq!((count(0, red), count(1, blue)), (0, 0));
        assert!(count(2, blue) >= 200, "the added page's");
    }

    /// PSHEET's wizard (PSH_WIZARD, #732): "wizardtabs 0 2": its tab
    /// control has a tab a page (MFC counts them) and stays hidden;
    /// "setactive", then Escape (Cancel): PSN_QUERYCANCEL to the page
    /// shown, PSN_RESET to every page made, "wizard result 0".
    #[test]
    fn psheets_wizard_hides_its_tabs_and_cancels_with_0() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        let sheet = 0x500;
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = |hwnd: u32, parent: u32, class: &str, id: u32, visible: bool| crate::win32::GuestWindow { hwnd, parent, class: class.into(), id, x: 10, y: 10, width: 300, height: 200, style: if parent != 0 { 0x4000_0000 } else { 0 }, visible, extra: vec![0; 32], ..Default::default() };
            shared.gui.windows.push(window(sheet, 0, "#32770", 0, true));
            shared.gui.windows.push(window(0x510, sheet, "SysTabControl32", ID_TABS, false));
            for n in 0..2 {
                let mut page = window(0x601 + n, sheet, "#32770", 0, false);
                page.wndproc = PAGE_PROC;
                shared.gui.windows.push(page);
            }
        }
        let pages = ["One", "Two"].iter().enumerate().map(|(n, t)| Page { handle: 0x7000 + n as u32, psp: 0, title: units(t), icon: None, template: 0, dlg_proc: 0, resource_id: 0, hwnd: 0x601 + n as u32 }).collect();
        let state = Sheet { wizard: true, wide: true, instance: 0, pages, current: usize::MAX, page_x: 7, page_y: 7, page_at: (0, 0), tabs: 0, changed: Vec::new(), images: 0 };
        ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.insert(sheet, state);
        lay_out_tabs(&ctx, &mut memory, sheet, (140, 100));
        // TCM_GETITEMCOUNT; not WS_VISIBLE.
        assert_eq!(tab_proc(&ctx, &mut memory, 0x510, 0x1304, 0, 0), 2, "wizardtabs: 2 tabs");
        assert!(!ctx.shared.borrow().gui.window(0x510).unwrap().visible, "wizardtabs: hidden");
        let mut pages = Pages { memory, ctx: ctx.clone(), told: Vec::new(), refuses: 0, killed: 0 };
        activate(&ctx, &mut pages, sheet, 0, true);
        assert_eq!(pages.told, ["setactive 1"]);
        assert_eq!(tab_proc(&ctx, &mut pages, 0x510, 0x130B, 0, 0), 0, "TCM_GETCURSEL follows the page");
        sheet_proc(&ctx, &mut pages, sheet, WM_COMMAND, IDCANCEL, 0);
        assert_eq!(pages.told[1..], ["querycancel 1", "reset 1", "reset 2"]);
        assert_eq!(ctx.shared.borrow().gui.window(sheet).unwrap().dlg_result, Some(0), "wizard result 0");
    }

    /// A context whose built-in window procedures are all reachable.
    fn with_builtin_procs() -> ApiContext {
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        ctx
    }

    const WS_EX_LAYOUTRTL: u32 = 0x0040_0000;

    /// The MIRROR guest's page template (`build_template`): a
    /// DLGTEMPLATEEX, WS_CHILD | DS_CONTROL, 160 x 60 dialog units, in
    /// the system font, with one button (id 200) at 7, 7, 50 x 14.
    fn mirror_page_template(ex_style: u32) -> Vec<u8> {
        let mut t = Vec::new();
        let words = |t: &mut Vec<u8>, values: &[u16]| values.iter().for_each(|v| t.extend_from_slice(&v.to_le_bytes()));
        let longs = |t: &mut Vec<u8>, values: &[u32]| values.iter().for_each(|v| t.extend_from_slice(&v.to_le_bytes()));
        words(&mut t, &[1, 0xFFFF]);
        longs(&mut t, &[0, ex_style, 0x4000_0400]);
        words(&mut t, &[1, 40, 40, 160, 60, 0, 0]);
        t.extend(crate::win32::nt6::testing::wide("MirrorDialog"));
        while t.len() % 4 != 0 {
            t.push(0);
        }
        // WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON.
        longs(&mut t, &[0, 0, 0x5001_0000]);
        words(&mut t, &[7, 7, 50, 14]);
        longs(&mut t, &[200]);
        words(&mut t, &[0xFFFF, 0x0080]);
        t.extend(crate::win32::nt6::testing::wide("Cancel"));
        words(&mut t, &[0]);
        t
    }

    /// The MIRROR guest's "a page is mirrored by its own template alone"
    /// and "a mirrored page's control is placed from its right edge"
    /// (`sheet_case`, #822, #901; Windows Server 2022 and 2025, run
    /// 50310332519): a sheet's page is WS_EX_LAYOUTRTL when its template
    /// says so and not otherwise, whatever SetProcessDefaultLayout said
    /// (the sheet itself is never mirrored); the button 7 dialog units
    /// from the template's left is that far from a mirrored page's right
    /// edge on the screen, and from an unmirrored one's left.
    #[test]
    fn a_sheets_page_is_mirrored_by_its_own_template_alone_and_its_control_is_placed_from_its_right() {
        const SHEET: u32 = 0x500;
        for (page_ex_style, process_layout) in [(0, 0), (WS_EX_LAYOUTRTL, 0), (0, 1), (WS_EX_LAYOUTRTL, 1)] {
            let what = format!("template {page_ex_style:#x}, process layout {process_layout}");
            let ctx = with_builtin_procs();
            ctx.shared.borrow_mut().ext.get_mut::<user::rtl::ProcessLayout>().0 = process_layout;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: SHEET, class: "#32770".into(), ex_style: sheet_ex_style(0), x: 100, y: 100, width: 400, height: 300, visible: true, extra: vec![0; 32], ..Default::default() });
            let mut pages = Pages { memory: Sparse::default(), ctx: ctx.clone(), told: Vec::new(), refuses: u32::MAX, killed: 0 };
            pages.memory.write_bytes(0x1000, &mirror_page_template(page_ex_style)).unwrap();
            // (Its PROPSHEETPAGE at 0x2000: no flags.)
            let page = Page { handle: 0x7000, psp: 0x2000, title: units("Page"), icon: None, template: 0x1000, dlg_proc: PAGE_PROC, resource_id: 0, hwnd: 0 };
            let state = Sheet { wizard: false, wide: true, instance: 0x40_0000, pages: vec![page], current: usize::MAX, page_x: 7, page_y: 7, page_at: (0, 0), tabs: 0, changed: Vec::new(), images: 0 };
            ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.insert(SHEET, state.clone());
            let page = create_page(&ctx, &mut pages, SHEET, &state, 0);
            assert_ne!(page, 0, "{what}");
            let shared = ctx.shared.borrow();
            let ex_style = |hwnd: u32| shared.gui.window(hwnd).unwrap().ex_style & WS_EX_LAYOUTRTL;
            assert_eq!(ex_style(SHEET), 0, "{what}: a property sheet takes no layout");
            assert_eq!(ex_style(page), page_ex_style, "{what}: a page is mirrored by its own template alone");
            let inner = shared.gui.windows.iter().find(|w| w.parent == page && w.id == 200).map(|w| w.hwnd).expect("the page's button");
            let (r_page, r_inner) = (user::window_screen_rect(&shared.gui, page), user::window_screen_rect(&shared.gui, inner));
            let base = controls::dialog_base_units(&shared, page);
            let (margin, width) = (controls::map_dialog_units(7, 0, base).0, controls::map_dialog_units(50, 0, base).0);
            let (from_left, from_right) = (r_inner.left - r_page.left, r_page.right - r_inner.right);
            assert_eq!(r_inner.width(), width, "{what}");
            if page_ex_style != 0 {
                assert_eq!(from_right, margin, "{what}: placed from the page's right edge");
                assert!(from_right < from_left, "{what}");
            } else {
                assert_eq!(from_left, margin, "{what}: placed from the page's left edge");
                assert!(from_left < from_right, "{what}");
            }
        }
    }

    /// The first and last dark column and the width of rows `y0..y1` of
    /// a window's client area as it is on the screen, left to right,
    /// after it is painted: the MIRROR guest's `client_spans` (a pixel
    /// is dark when its red, green and blue are all below 0x60).
    fn dark_columns(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, y0: i32, y1: i32) -> (i32, i32, i32) {
        let (w, h) = user::client_size(ctx.shared.borrow().gui.window(hwnd).unwrap());
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = shared.gui.window_mut(hwnd).unwrap();
            window.update = crate::win32::gfx::Region::from_rect(crate::win32::gfx::Rect::new(0, 0, w, h));
            window.erase = true;
        }
        user::send(ctx, memory, hwnd, 0x000F, 0, 0);
        let mut shared = ctx.shared.borrow_mut();
        let top = shared.gui.top_level_for(hwnd).unwrap();
        let device = user::with_painter(&mut shared, hwnd, true, |p| p.device(crate::win32::gfx::Rect::new(0, y0, w, y1.min(h)))).unwrap();
        let surface = &shared.gdi.surfaces[&top];
        let dark = |c: u32| (c >> 16) & 0xFF < 0x60 && (c >> 8) & 0xFF < 0x60 && c & 0xFF < 0x60;
        let columns: Vec<i32> = (device.left..device.right).filter(|&x| (device.top..device.bottom).any(|y| surface.get(x, y).is_some_and(dark))).map(|x| x - device.left).collect();
        (columns.first().copied().unwrap_or(w), columns.last().copied().unwrap_or(-1), w)
    }

    /// The MIRROR guest's `check_at_right` checks (#821, #901; Windows
    /// Server 2022 and 2025, run 50310332519): in a WS_EX_LAYOUTRTL
    /// window (frameless, 400 x 300), "a mirrored list view's columns
    /// start at its right", and so do a tab control's tabs, a toolbar's
    /// buttons, a status bar's parts and a tree view's items: the
    /// controls inherit the layout, and what they draw (the first row,
    /// the tabs, the buttons, the parts, the items) is all in the right
    /// half of their client areas on the screen, where in an unmirrored
    /// window it starts at their left. The controls, their styles,
    /// places and contents are the guest's.
    #[test]
    fn a_mirrored_windows_common_controls_start_at_its_right() {
        use crate::win32::nt6::testing::wide;
        const TOP: u32 = 0x20;
        let spans = |ex_style: u32| {
            let ctx = with_builtin_procs();
            {
                let mut shared = ctx.shared.borrow_mut();
                let wndproc = *ctx.builtin.get("DefWindowProcA").expect("DefWindowProcA");
                // WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN.
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, wndproc, class: "MirrorCtl".into(), style: 0x9200_0000, ex_style, x: 100, y: 100, width: 400, height: 300, visible: true, ..Default::default() });
                shared.gui.active_hwnd = TOP;
                // A white window, as the guest's.
                let shared = &mut *shared;
                user::ensure_surface(shared, TOP);
                let surface = shared.gdi.surfaces.get_mut(&TOP).unwrap();
                for (x, y) in (0..400).flat_map(|x| (0..300).map(move |y| (x, y))) {
                    surface.put(x, y, 0xFF_FFFF);
                }
            }
            let mut memory = Sparse::default();
            let child = |memory: &mut Sparse, class: &str, child_ex_style: u32, style: u32, at: [i32; 4], id: u32| {
                let params = user::CreateParams { class: class.into(), ex_style: child_ex_style, style: 0x5000_0000 | style, x: at[0], y: at[1], width: at[2], height: at[3], parent: TOP, menu: id, wide: true, ..Default::default() };
                let hwnd = user::create_window(&ctx, memory, params);
                assert_ne!(hwnd, 0, "{class}");
                assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().ex_style & WS_EX_LAYOUTRTL, ex_style, "{class} inherits its parent's layout");
                hwnd
            };
            // The texts, and a structure to send.
            let text = |memory: &mut Sparse, index: u32, text: &str| {
                let at = 0xA_0000 + 0x100 * index;
                memory.write_bytes(at, &wide(text)).unwrap();
                at
            };
            let (item, rect) = (0xA_2000, 0xA_3000);
            let fields = |memory: &mut Sparse, at: u32, values: &[(u32, u32)]| {
                for &(offset, value) in values {
                    memory.write_u32(at + offset, value).unwrap();
                }
            };
            // A report list view (WS_EX_CLIENTEDGE): columns "One" 60
            // and "Two" 80; "alpha"/"one", "beta"/"two".
            let list = child(&mut memory, "SysListView32", 0x200, LVS_REPORT, [170, 120, 220, 90], 7);
            for (index, (title, width)) in [("One", 60), ("Two", 80)].into_iter().enumerate() {
                let title = text(&mut memory, index as u32, title);
                fields(&mut memory, item, &[(0, 2 | 4), (4, 0), (8, width), (12, title), (16, 0), (20, 0)]); // LVCF_WIDTH | LVCF_TEXT
                assert_eq!(user::send(&ctx, &mut memory, list, 0x1061, index as u32, item), index as u32, "LVM_INSERTCOLUMNW");
            }
            for (index, (label, sub)) in [("alpha", "one"), ("beta", "two")].into_iter().enumerate() {
                let (label, sub) = (text(&mut memory, 2 + 2 * index as u32, label), text(&mut memory, 3 + 2 * index as u32, sub));
                fields(&mut memory, item, &[(0, 1), (4, index as u32), (8, 0), (12, 0), (16, 0), (20, label)]); // LVIF_TEXT
                assert_eq!(user::send(&ctx, &mut memory, list, 0x104D, 0, item), index as u32, "LVM_INSERTITEMW");
                fields(&mut memory, item, &[(8, 1), (20, sub)]);
                user::send(&ctx, &mut memory, list, 0x104C, 0, item); // LVM_SETITEMW
            }
            // A tab control: "First", "Second".
            let tab = child(&mut memory, "SysTabControl32", 0, 0, [170, 10, 220, 28], 8);
            for (index, title) in ["First", "Second"].into_iter().enumerate() {
                let title = text(&mut memory, 8 + index as u32, title);
                fields(&mut memory, item, &[(0, 1), (4, 0), (8, 0), (12, title), (16, 0), (20, 0)]); // TCIF_TEXT
                assert_eq!(user::send(&ctx, &mut memory, tab, 0x133E, index as u32, item), index as u32, "TCM_INSERTITEMW");
            }
            // A toolbar (CCS_NORESIZE | CCS_NOPARENTALIGN | CCS_NODIVIDER
            // | TBSTYLE_LIST): "Alpha", "Beta".
            let tool = child(&mut memory, "ToolbarWindow32", 0, 0x4 | 0x8 | 0x40 | 0x1000, [170, 44, 220, 30], 9);
            user::send(&ctx, &mut memory, tool, 0x41E, 20, 0); // TB_BUTTONSTRUCTSIZE
            for (index, title) in ["Alpha", "Beta"].into_iter().enumerate() {
                let title = text(&mut memory, 10 + index as u32, title);
                // I_IMAGENONE; TBSTATE_ENABLED, BTNS_SHOWTEXT | BTNS_AUTOSIZE.
                fields(&mut memory, item + 20 * index as u32, &[(0, -2i32 as u32), (4, 300 + index as u32), (8, 0x04 | 0x50 << 8), (12, 0), (16, title)]);
            }
            assert_eq!(user::send(&ctx, &mut memory, tool, 0x444, 2, item), 1, "TB_ADDBUTTONSW");
            // A status bar: parts ending at 100 and at its right edge,
            // "Ready" and "Second part".
            let status = child(&mut memory, "msctls_statusbar32", 0, 0, [0, 0, 0, 0], 10);
            fields(&mut memory, item, &[(0, 100), (4, -1i32 as u32)]);
            assert_eq!(user::send(&ctx, &mut memory, status, 0x404, 2, item), 1, "SB_SETPARTS");
            for (index, title) in ["Ready", "Second part"].into_iter().enumerate() {
                let title = text(&mut memory, 12 + index as u32, title);
                assert_eq!(user::send(&ctx, &mut memory, status, 0x40B, index as u32, title), 1, "SB_SETTEXTW");
            }
            // A tree view (WS_EX_CLIENTEDGE; TVS_HASBUTTONS |
            // TVS_HASLINES | TVS_LINESATROOT): "Root" and its "Leaf",
            // expanded.
            let tree = child(&mut memory, "SysTreeView32", 0x200, 0x1 | 0x2 | 0x4, [170, 215, 220, 50], 11);
            let title = text(&mut memory, 14, "Root");
            fields(&mut memory, item, &[(0, 0), (4, 0xFFFF_0002), (8, 1), (12, 0), (16, 0), (20, 0), (24, title)]); // TVI_LAST, TVIF_TEXT
            let root = user::send(&ctx, &mut memory, tree, 0x1132, 0, item); // TVM_INSERTITEMW
            assert_ne!(root, 0, "TVM_INSERTITEMW");
            let title = text(&mut memory, 15, "Leaf");
            fields(&mut memory, item, &[(0, root), (24, title)]);
            user::send(&ctx, &mut memory, tree, 0x1132, 0, item);
            user::send(&ctx, &mut memory, tree, 0x1102, 2, root); // TVM_EXPAND, TVE_EXPAND
            // The list view's first row (LVM_GETITEMRECT, LVIR_BOUNDS).
            fields(&mut memory, rect, &[(0, 0), (4, 0), (8, 0), (12, 0)]);
            user::send(&ctx, &mut memory, list, 0x100E, 0, rect);
            let (row_top, row_bottom) = (memory.read_u32(rect + 4).unwrap() as i32, memory.read_u32(rect + 12).unwrap() as i32);
            assert!(row_bottom > row_top, "the first row: {row_top}..{row_bottom}");
            [
                ("a list view's columns", dark_columns(&ctx, &mut memory, list, row_top, row_bottom)),
                ("a tab control's tabs", dark_columns(&ctx, &mut memory, tab, 0, 28)),
                ("a toolbar's buttons", dark_columns(&ctx, &mut memory, tool, 0, 30)),
                ("a status bar's parts", dark_columns(&ctx, &mut memory, status, 0, 30)),
                ("a tree view's items", dark_columns(&ctx, &mut memory, tree, 0, 50)),
            ]
        };
        // The guest's check_at_right.
        for (what, (left, right, width)) in spans(WS_EX_LAYOUTRTL) {
            assert!(right > left && left > width / 2 - 8, "mirrored, {what} start at its right: dark columns {left}..={right} of {width}");
        }
        for (what, (left, right, width)) in spans(0) {
            assert!(right > left && left < 40 && right < width - 8, "left to right, {what} start at its left: dark columns {left}..={right} of {width}");
        }
    }
}
