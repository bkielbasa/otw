//! Property sheets and wizards (`PropertySheet`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;


pub(super) const PSH_PROPTITLE: u32 = 0x1;
/// No Apply button.
const PSH_NOAPPLYNOW: u32 = 0x80;
const PSH_PROPSHEETPAGE: u32 = 0x8;
pub(super) const PSH_WIZARD: u32 = 0x20;
const PSH_USEPSTARTPAGE: u32 = 0x40;
const PSH_HASHELP: u32 = 0x200;
const PSH_USECALLBACK: u32 = 0x100;
const PSH_MODELESS: u32 = 0x400;
const PSH_WIZARD97: u32 = 0x0100_0000;
const PSH_WIZARD_LITE: u32 = 0x0040_0000;
const PSH_AEROWIZARD: u32 = 0x4000;

pub(super) const PSP_DLGINDIRECT: u32 = 0x1;
/// The page's tab shows an icon (#766): PSP_USEHICON's hIcon, or
/// PSP_USEICONID's pszIcon, an icon resource of the page's module.
pub(super) const PSP_USEHICON: u32 = 0x2;
pub(super) const PSP_USEICONID: u32 = 0x4;
/// The page's tab is titled by pszTitle (a string or a string resource's
/// id), not by its template's caption.
pub(super) const PSP_USETITLE: u32 = 0x8;
const PSP_USECALLBACK: u32 = 0x80;

pub(super) const PSN_SETACTIVE: u32 = -200i32 as u32;
pub(super) const PSN_KILLACTIVE: u32 = -201i32 as u32;
pub(super) const PSN_APPLY: u32 = -202i32 as u32;
pub(super) const PSN_RESET: u32 = -203i32 as u32;
const PSN_WIZBACK: u32 = -206i32 as u32;
const PSN_WIZNEXT: u32 = -207i32 as u32;
const PSN_WIZFINISH: u32 = -208i32 as u32;
pub(super) const PSN_QUERYCANCEL: u32 = -209i32 as u32;
/// A page's answers to PSN_APPLY: PSNRET_INVALID (go to the page) and
/// PSNRET_INVALID_NOCHANGEPAGE (stay); either stops the sheet closing.
const PSNRET_INVALID: u32 = 1;

pub(super) const TCN_SELCHANGE: u32 = -551i32 as u32;
pub(super) const TCN_SELCHANGING: u32 = -552i32 as u32;

const ID_BACK: u32 = 0x3023;
const ID_NEXT: u32 = 0x3024;
const ID_FINISH: u32 = 0x3025;
pub(super) const ID_APPLY: u32 = 0x3021;
const ID_LINE: u32 = 0x3026;
/// The sheet's tab control (hidden in wizards), which MFC looks up.
pub(super) const ID_TABS: u32 = 0x3020;
pub(super) const IDOK: u32 = 1;
pub(super) const IDCANCEL: u32 = 2;
const IDHELP: u32 = 9;

const WM_INITDIALOG: u32 = 0x0110;
pub(super) const WM_COMMAND: u32 = 0x0111;
pub(super) const WM_NOTIFY: u32 = 0x004E;
pub(super) const WM_DESTROY: u32 = 0x0002;

/// A page of a sheet.
#[derive(Clone, Debug)]
pub struct Page {
    /// The page as the program named it: its HPROPSHEETPAGE, or its
    /// PROPSHEETPAGE in the header's array (PSM_SETCURSEL,
    /// PSM_REMOVEPAGE and PSM_INDEXTOPAGE name pages by it).
    pub(super) handle: u32,
    /// The sheet's copy of the page's PROPSHEETPAGE (passed to the page).
    pub(super) psp: u32,
    /// Its tab's title (#732): PSP_USETITLE's pszTitle, else its
    /// template's caption; UTF-16, a W program's whole.
    pub(super) title: Vec<u16>,
    /// Its tab's icon (#766), small (SM_CXSMICON): PSP_USEHICON's or
    /// PSP_USEICONID's.
    pub(super) icon: Option<crate::win32::icon::IconImage>,
    /// Its DLGTEMPLATE, whole: a 64-bit program's PSP_DLGINDIRECT one may
    /// be above 4 GiB (#2161).
    pub(super) template: u64,
    pub(super) dlg_proc: u32,
    /// Resource id of the page's template (for PSN_WIZNEXT jumps).
    pub(super) resource_id: u32,
    pub(super) hwnd: u32,
}

/// The state of an open property sheet.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub(super) wizard: bool,
    pub(super) wide: bool,
    pub(super) instance: u32,
    pub(super) pages: Vec<Page>,
    pub(super) current: usize,
    /// Where pages go, in dialog units.
    pub(super) page_x: i32,
    pub(super) page_y: i32,
    /// Where pages go in the frame's client area, in pixels: inside the
    /// tab control's display area (#732), or where the wizard's are.
    pub(super) page_at: (i32, i32),
    /// How large every page is made, in pixels: the tab control's display
    /// area, the largest page's width and height (psh2004.c, run
    /// 51750526530: pages of 220 x 150, 120 x 60 and 300 x 40 dialog
    /// units all 450 x 244; 7-Zip's Options pages, #2004). (0, 0): each
    /// its own (a wizard's).
    pub(super) page_size: (i32, i32),
    /// The tab control showing a tab a page (0: none yet; a wizard's has
    /// no tabs).
    pub(super) tabs: u32,
    /// The pages that sent PSM_CHANGED since the last apply: Apply is
    /// enabled while there are some.
    pub(super) changed: Vec<u32>,
    /// The image list of the pages' icons given to the tab control
    /// (#766; 0: no page has one yet).
    pub(super) images: u32,
}


pub(super) fn rd(memory: &mut dyn GuestMemory, va: u32) -> u32 {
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
/// program's whole, an A one's through the code page (#717). At its whole
/// address: a 64-bit program's may be above 4 GiB (#2076).
pub(super) fn text_at(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if va < 0x10000 {
        return Vec::new();
    }
    if wide {
        unicode::read_wstr_at(memory, va)
    } else {
        unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
    }
}

/// A Rust string as UTF-16.
pub(crate) fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// A page's tab title (#732): with PSP_USETITLE its pszTitle, a string
/// (A or W) or a string resource's id in its module; else its template's
/// caption, kept whole (#677).
pub(super) fn page_title(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, instance: u32, title_va: u64, template: Option<&DialogTemplate>, wide: bool) -> Vec<u16> {
    if flags & PSP_USETITLE != 0 {
        // (A string at its whole address, an id only under 0x10000 of
        // the whole value, #2161.)
        if title_va >= 0x10000 {
            return text_at(memory, title_va, wide);
        }
        if title_va != 0 {
            let module = if instance != 0 { instance } else { ctx.image_base };
            return user::resource_string_units(memory, module, title_va as u32).unwrap_or_default();
        }
        return Vec::new();
    }
    match template {
        Some(t) if !t.title_wide.is_empty() => t.title_wide.clone(),
        Some(t) => unicode::ansi_to_wide(&t.title),
        None => Vec::new(),
    }
}

/// Build a page from a PROPSHEETPAGE in guest memory, at a whole address
/// (a 64-bit program's array of them may be above 4 GiB, #2161); its
/// pointers (pszTemplate or pResource, pszIcon, pszTitle) read whole.
fn load_page(ctx: &ApiContext, memory: &mut dyn GuestMemory, psp: u64, wide: bool) -> Option<Page> {
    let size = memory.read_u32_at(psp).unwrap_or(0).clamp(40, 160);
    let bytes = memory.read_bytes_at(psp, size as usize)?;
    let copy = ctx.shared.borrow_mut().heap.alloc(size)?;
    let _ = memory.write_bytes(copy, &bytes);
    let pointer = |memory: &mut dyn GuestMemory, index: u32| memory.read_ptr(copy + psp_field(ctx, index)).unwrap_or(0);
    let flags = rd(memory, copy + psp_field(ctx, 1));
    let instance = pointer(memory, 2);
    let instance = crate::win32::vmem::images::internal_address(ctx, memory, instance);
    let name = pointer(memory, 3);
    let (template, resource_id) = if flags & PSP_DLGINDIRECT != 0 {
        (name, 0)
    } else {
        let resource = if name < 0x10000 {
            ResName::Id(name as u32)
        } else {
            ResName::Name(String::from_utf16_lossy(&text_at(memory, name, wide)).to_ascii_uppercase())
        };
        let (va, _) = user::find_resource_any(ctx, memory, instance, &ResName::Id(5), &resource)?;
        (u64::from(va), if name < 0x10000 { name as u32 } else { 0 })
    };
    // Code above 4 GiB is kept as a thunk (#280).
    let dlg_proc = crate::win32::x64::read_code(ctx, memory, copy + psp_field(ctx, 6));
    if wide {
        unicode::mark_unicode(ctx, dlg_proc);
    }
    let parsed = controls::parse_template_at(memory, template);
    let title_va = pointer(memory, 5);
    let title = page_title(ctx, memory, flags, instance, title_va, parsed.as_ref(), wide);
    let icon_va = pointer(memory, 4);
    let icon = page_icon(ctx, memory, flags, instance, icon_va, wide);
    // (The page as the program names it in PSM_* messages: their lParam's
    // low half.)
    Some(Page { handle: psp as u32, psp: copy, title, icon, template, dlg_proc, resource_id, hwnd: 0 })
}

/// The small icon of a page's tab (#766), as Wine's
/// PROPSHEET_CollectPageInfo: PSP_USEHICON's hIcon, or PSP_USEICONID's
/// pszIcon (an icon resource's id or name) loaded from the page's module
/// at SM_CXSMICON; None without either, or when there is no such icon.
pub(super) fn page_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, instance: u32, icon: u64, wide: bool) -> Option<crate::win32::icon::IconImage> {
    const SMALL: i32 = 16;
    if flags & PSP_USEHICON != 0 {
        // (An HICON: OTW's handle.)
        return crate::win32::icon::icon_image(ctx, icon as u32, SMALL);
    }
    if flags & PSP_USEICONID == 0 || icon == 0 {
        return None;
    }
    // (pszIcon's name whole, #2161.)
    let name = if icon < 0x10000 { ResName::Id(icon as u32) } else { ResName::Name(String::from_utf16_lossy(&text_at(memory, icon, wide)).to_ascii_uppercase()) };
    let module = if instance != 0 { instance } else { ctx.image_base };
    crate::win32::icon::load(ctx, memory, module, &name, SMALL)
}

/// Give the sheet's tab control the pages' icons (#766): an image list of
/// small icons, one for each page that has one in page order, and each
/// such page's tab its image (TCITEM.iImage); the others none. Nothing
/// while no page has an icon.
fn set_tab_icons(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32) {
    let Some((tabs, icons, images)) = with_sheet(ctx, sheet_hwnd, |s| (s.tabs, s.pages.iter().map(|p| p.icon.clone()).collect::<Vec<_>>(), s.images)) else {
        return;
    };
    if tabs == 0 || images == 0 && icons.iter().all(Option::is_none) {
        return;
    }
    let images = if images != 0 {
        images
    } else {
        // ImageList_Create(SM_CXSMICON, SM_CYSMICON, ILC_COLOR32 | ILC_MASK, 1, 1).
        let list = crate::win32::commctrl::add_image_list(ctx, memory, crate::win32::commctrl::ImageList::new(16, 16, 0x21, 1, 1));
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
pub(super) fn frame_template(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: &DialogTemplate) -> u32 {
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
pub(super) fn frame_font(first_page: Option<&DialogTemplate>) -> (u32, Option<TemplateFont>) {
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
pub(super) const PSH_RTLREADING: u32 = 0x800;

/// A property sheet's extended style: WS_EX_CONTROLPARENT, and with
/// PSH_RTLREADING WS_EX_RTLREADING. That flag does not mirror the sheet:
/// on Windows Server 2022 and 2025 the sheet gets WS_EX_RTLREADING and
/// nothing else changes, its buttons, tabs and pages where they were;
/// PSP_RTLREADING changes no window style; only a page whose template is
/// WS_EX_LAYOUTRTL is mirrored, and SetProcessDefaultLayout(LAYOUT_RTL)
/// does not mirror a sheet (#822, run 50310332519 of the MIRROR guest).
pub(super) fn sheet_ex_style(flags: u32) -> u32 {
    0x0001_0000 | if flags & PSH_RTLREADING != 0 { 0x2000 } else { 0 }
}

/// Where the sheet's template puts it (dialog units from its owner's
/// client area): Windows' template is at 20, 20 (#2135).
const SHEET_TEMPLATE_AT: i32 = 20;

/// Where a property sheet goes once it is laid out (#2135; psh2135.c,
/// run 51765366020, Windows Server 2022 and 2025, comctl32 5 and 6, modal
/// and modeless, PSH_PROPSHEETPAGE or HPROPSHEETPAGEs alike): its top left
/// 16 right of and below its owner's window's, whatever the owner's or the
/// sheet's size; with no owner a default cascade place, 26 apart from the
/// work area's corner (26, 78, 104, 130, 156 on runs one after another).
/// Not centred: its template has no DS_CENTER, and where PSCB_PRECREATE
/// moved it or DS_CENTER taken off changes nothing. Then kept in the work
/// area `work`: no further right than its right edge, no lower than 4
/// above its bottom, at least its top left (an owner partly off the
/// screen, a minimized one at -32000). 7-Zip File Manager's Options sheet
/// opened at the top of the screen, centred over an owner smaller than it.
pub(super) fn sheet_place(owner: Option<crate::win32::gfx::Rect>, (width, height): (i32, i32), work: crate::win32::gfx::Rect, cascade: i32) -> (i32, i32) {
    let (x, y) = match owner {
        Some(owner) => (owner.left + 16, owner.top + 16),
        None => (work.left + 26 * cascade, work.top + 26 * cascade),
    };
    (x.min(work.right - width).max(work.left), y.min(work.bottom - 4 - height).max(work.top))
}

/// Move a laid-out sheet where Windows puts it (`sheet_place`).
pub(super) fn place_sheet(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet: u32, owner: u32) {
    let (owner_rect, size, work, cascade) = {
        let shared = ctx.shared.borrow();
        let Some(size) = shared.gui.window(sheet).map(|w| (w.width, w.height)) else { return };
        let owner_rect = shared.gui.window(owner).map(|w| if w.minimized { crate::win32::gfx::Rect::sized(-32000, -32000, 160, 28) } else { user::window_screen_rect(&shared.gui, owner) });
        // (The next default place, as CreateWindow's CW_USEDEFAULT counts.)
        let cascade = 1 + shared.gui.windows.iter().filter(|w| w.parent == 0 && w.style & user::WS_CAPTION != 0 && w.hwnd != sheet).count() as i32 % 6;
        (owner_rect, size, user::work_area(&shared.gui), cascade)
    };
    let (x, y) = sheet_place(owner_rect, size, work, cascade);
    // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, sheet, 0, x, y, 0, 0, 0x1 | 0x4 | 0x10);
}

/// `PropertySheet` of a PROPSHEETHEADER at a whole address: a 64-bit
/// program's, and the pages, caption and page array it points to, may be
/// above 4 GiB (#2161); its pointers are read whole.
pub(super) fn property_sheet_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, header: u64, wide: bool) -> u32 {
    let field = |memory: &mut dyn GuestMemory, index: u32| memory.read_u32_at(header + u64::from(psh_field(ctx, index))).unwrap_or(0);
    let pointer = |memory: &mut dyn GuestMemory, index: u32| memory.read_ptr_at(header + u64::from(psh_field(ctx, index))).unwrap_or(0);
    let flags = field(memory, 1);
    let parent = field(memory, 2);
    let instance = pointer(memory, 3);
    let instance = crate::win32::vmem::images::internal_address(ctx, memory, instance);
    let caption_va = pointer(memory, 5);
    // (A resource string's id below 0x10000: none.)
    let mut caption = text_at(memory, caption_va, wide);
    if flags & PSH_PROPTITLE != 0 {
        caption = [units("Properties for "), caption].concat();
    }
    let count = field(memory, 6).min(64);
    let start = field(memory, 7);
    let pages_va = pointer(memory, 8);
    let callback = if flags & PSH_USECALLBACK != 0 {
        let address = pointer(memory, 9);
        crate::win32::x64::code(ctx, memory, address)
    } else {
        0
    };
    let wizard = flags & (PSH_WIZARD | PSH_WIZARD97 | PSH_WIZARD_LITE | PSH_AEROWIZARD) != 0;

    let mut pages = Vec::new();
    let mut cursor = pages_va;
    for _ in 0..count {
        let psp = if flags & PSH_PROPSHEETPAGE != 0 {
            let psp = cursor;
            cursor += u64::from(memory.read_u32_at(psp).unwrap_or(0).max(40));
            psp
        } else {
            let handle = memory.read_ptr_at(cursor).unwrap_or(0);
            cursor += if ctx.shared.borrow().x64 { 8 } else { 4 };
            handle
        };
        // (HPROPSHEETPAGEs are OTW's copies, below 4 GiB.)
        let page_wide = wide || ctx.shared.borrow().gui.unicode_pages.contains(&(psp as u32));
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
        match controls::parse_template_at(memory, page.template) {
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
    let (font_style, font) = frame_font(controls::parse_template_at(memory, pages[0].template).as_ref());
    let mut frame = DialogTemplate {
        // WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME | DS_3DLOOK, DS_SETFONT
        // (and the page's DS_FIXEDSYS); no DS_CENTER, at 20, 20, as
        // Windows' template is (#2135, `sheet_place`).
        style: 0x80C8_0000 | 0x80 | 0x4 | font_style,
        // WS_EX_CONTROLPARENT, and WS_EX_RTLREADING with PSH_RTLREADING.
        ex_style: sheet_ex_style(flags),
        x: SHEET_TEMPLATE_AT,
        y: SHEET_TEMPLATE_AT,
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
            // (Where it is made: its place once laid out is its owner's.)
            (frame.x, frame.y) = (adjusted.x, adjusted.y);
        }
        ctx.shared.borrow_mut().heap.free(template);
    }
    let modeless = flags & PSH_MODELESS != 0;
    frame.style &= !0x1000_0000; // shown once the first page is ready
    let proc_va = ctx.builtin_proc("OTW_PropSheetProc");
    let sheet = Sheet { wizard, wide, instance, pages, current: usize::MAX, page_x, page_y, page_at: (0, 0), page_size: (0, 0), tabs: 0, changed: Vec::new(), images: 0 };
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
    place_sheet(ctx, memory, hwnd, parent);
    activate(ctx, memory, hwnd, start, true);
    if modeless {
        user::show_window(ctx, memory, hwnd, 5);
        return hwnd;
    }
    let modal_owner = user::ModalOwner::disable(ctx, memory, parent);
    user::show_window(ctx, memory, hwnd, 5);
    let result = controls::run_modal_with(ctx, memory, hwnd, modal_owner);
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
pub(super) fn lay_out_tabs(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, (page_cx, page_cy): (i32, i32)) {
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
    set_tab_icons(ctx, memory, sheet_hwnd);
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
        s.page_size = (page_w, page_h);
        s.tabs = tabs;
    });
}

fn with_sheet<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Sheet) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.get_mut(&hwnd).map(f)
}

/// Send a PSN_* notification to a page; returns its DWL_MSGRESULT.
pub(super) fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet: u32, page: u32, code: u32) -> u32 {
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
pub(super) fn activate(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, index: usize, forward: bool) {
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

pub(super) fn create_page(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, sheet: &Sheet, index: usize) -> u32 {
    let page = &sheet.pages[index];
    let flags = rd(memory, page.psp + psp_field(ctx, 1));
    if flags & PSP_USECALLBACK != 0 {
        // PSPCB_CREATE: MFC hooks the page's window creation here.
        let callback = crate::win32::x64::read_code(ctx, memory, page.psp + psp_field(ctx, 8));
        if callback != 0 && memory.call_guest(callback, &[0, 2, page.psp]) == Some(0) {
            return 0;
        }
    }
    let Some(mut template) = controls::parse_template_at(memory, page.template) else {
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
    let instance = memory.read_ptr(page.psp + psp_field(ctx, 2)).unwrap_or(0);
    let instance = crate::win32::vmem::images::internal_address(ctx, memory, instance);
    let instance = if instance != 0 { instance } else { sheet.instance };
    let hwnd = controls::create_dialog_from(ctx, memory, instance, &template, sheet_hwnd, page.dlg_proc, page.psp);
    if hwnd != 0 && sheet.page_at != (0, 0) {
        // In the tab control's display area, filling it (SWP_NOZORDER |
        // SWP_NOACTIVATE; a wizard's page keeps its size: SWP_NOSIZE).
        let (width, height) = sheet.page_size;
        let flags = if sheet.page_size == (0, 0) { 0x1 | 0x4 | 0x10 } else { 0x4 | 0x10 };
        user::set_window_pos(ctx, memory, hwnd, 0, sheet.page_at.0, sheet.page_at.1, width, height, flags);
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

pub(super) fn end(ctx: &ApiContext, _memory: &mut dyn GuestMemory, sheet_hwnd: u32, result: u32) {
    controls::end_dialog_with(ctx, sheet_hwnd, result);
}

/// The buttons, by PSBTN_* index: Back, Next, Finish, OK, Apply, Cancel.
pub(super) fn press(ctx: &ApiContext, memory: &mut dyn GuestMemory, sheet_hwnd: u32, button: u32) {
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
    let Some(page) = load_page(ctx, memory, u64::from(handle), page_wide) else {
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
        set_tab_icons(ctx, memory, sheet_hwnd);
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
        set_tab_icons(ctx, memory, sheet_hwnd);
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
            // (The text whole: a 64-bit program's may be above 4 GiB,
            // Round 20 of #2028.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            let label = text_at(memory, at, msg == 0x479);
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
            // (The text whole, an ID only when the whole value is under
            // 0x10000, Round 20 of #2028.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            let mut title = if at < 0x10000 {
                let instance = ctx.shared.borrow().gui.ext.get::<Controls>().property_sheets.get(&hwnd).map(|s| s.instance).unwrap_or(0);
                let module = if instance != 0 { instance } else { ctx.image_base };
                user::resource_string_units(memory, module, lparam).unwrap_or_default()
            } else {
                text_at(memory, at, msg == 0x478)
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
            // (The program's MSG whole, Round 20 of #2028.)
            let msg_at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            let result = controls::is_dialog_message_for(ctx, memory, hwnd, msg_at);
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
