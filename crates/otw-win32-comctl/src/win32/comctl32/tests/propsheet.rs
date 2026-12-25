#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
    let state = Sheet { wizard: false, wide: true, instance: 0, pages, current: usize::MAX, page_x: 7, page_y: 7, page_at: (0, 0), page_size: (0, 0), tabs: 0, changed: Vec::new(), images: 0 };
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
    assert_eq!(state.page_size, (page_w, page_h), "every page is made the largest one's size (#2004)");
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
    let state = Sheet { wizard: true, wide: true, instance: 0, pages, current: usize::MAX, page_x: 7, page_y: 7, page_at: (0, 0), page_size: (0, 0), tabs: 0, changed: Vec::new(), images: 0 };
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
        let state = Sheet { wizard: false, wide: true, instance: 0x40_0000, pages: vec![page], current: usize::MAX, page_x: 7, page_y: 7, page_at: (0, 0), page_size: (0, 0), tabs: 0, changed: Vec::new(), images: 0 };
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

/// #2004, as Windows Server 2022 and 2025 (psh2004.c, run 51750526530,
/// comctl32 5 and 6): every page of a tabbed sheet fills the tab
/// control's display area, as wide and as high as the largest page,
/// whatever its own template's size (pages of 220 x 150, 120 x 60 and
/// 300 x 40 dialog units all 450 x 244 at 10, 29); a wizard's page keeps
/// its own. 7-Zip's smaller Options pages left the rest of the area in
/// the tab control's colour.
#[test]
fn a_sheets_pages_fill_its_tab_controls_display_area() {
    const SHEET: u32 = 0x500;
    const ORACLE: &str = include_str!("../../testdata/psh2004-windows.txt");
    let numbers = |s: &str| -> Vec<i32> { s.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
    let area = numbers(ORACLE.lines().find_map(|l| l.strip_prefix("  display area ")).unwrap());
    let placed: Vec<Vec<i32>> = ORACLE.lines().filter_map(|l| l.strip_prefix("  page ")).map(|l| numbers(l)[..4].to_vec()).collect();
    assert_eq!(placed.len(), 3);
    assert!(placed.iter().all(|p| *p == area), "on Windows every page is the display area: {placed:?}");
    let (at, size) = ((area[0], area[1]), (area[2] - area[0], area[3] - area[1]));
    for page_size in [size, (0, 0)] {
        let ctx = with_builtin_procs();
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: SHEET, class: "#32770".into(), ex_style: sheet_ex_style(0), x: 100, y: 100, width: 480, height: 340, visible: true, extra: vec![0; 32], ..Default::default() });
        let mut pages = Pages { memory: Sparse::default(), ctx: ctx.clone(), told: Vec::new(), refuses: u32::MAX, killed: 0 };
        // (160 x 60 dialog units.)
        pages.memory.write_bytes(0x1000, &mirror_page_template(0)).unwrap();
        let page = Page { handle: 0x7000, psp: 0x2000, title: units("Page"), icon: None, template: 0x1000, dlg_proc: PAGE_PROC, resource_id: 0, hwnd: 0 };
        let state = Sheet { wizard: page_size == (0, 0), wide: true, instance: 0x40_0000, pages: vec![page], current: usize::MAX, page_x: 7, page_y: 7, page_at: at, page_size, tabs: 0, changed: Vec::new(), images: 0 };
        ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().property_sheets.insert(SHEET, state.clone());
        let page = create_page(&ctx, &mut pages, SHEET, &state, 0);
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(page).unwrap();
        let own = controls::map_dialog_units(160, 60, controls::dialog_base_units(&shared, page));
        assert_eq!((w.x, w.y), at, "in the display area");
        if page_size == (0, 0) {
            assert_eq!((w.width, w.height), own, "a wizard's page: its own size");
        } else {
            assert_eq!((w.width, w.height), page_size, "the display area's size, not its own {own:?}");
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

/// psh2135.c's cases as Windows Server 2022 printed them (run 51765366020,
/// comctl32 6; version 5 and Server 2025 the same but for the work area
/// and the default cascade place): (case, work area, owner or None, the
/// sheet once shown), each a rectangle (left, top, right, bottom).
#[allow(clippy::type_complexity)]
fn psh2135_cases() -> Vec<(String, crate::win32::gfx::Rect, Option<crate::win32::gfx::Rect>, crate::win32::gfx::Rect)> {
    use crate::win32::gfx::Rect;
    const ORACLE: &str = include_str!("../../testdata/psh2135-windows.txt");
    let rect = |line: &str| {
        let n: Vec<i32> = line.split_whitespace().take(4).map(|n| n.parse().unwrap()).collect();
        Rect::new(n[0], n[1], n[2], n[3])
    };
    let mut cases = Vec::new();
    let (mut name, mut work, mut owner) = (String::new(), Rect::default(), None);
    for line in ORACLE.lines() {
        if let Some(rest) = line.strip_prefix("case ") {
            name = rest.to_string();
            owner = None;
        } else if let Some(rest) = line.strip_prefix("  work area ") {
            work = rect(rest);
        } else if let Some(rest) = line.strip_prefix("  owner ").filter(|r| *r != "none") {
            owner = Some(rect(rest));
        } else if let Some(rest) = line.strip_prefix("  shown ") {
            cases.push((name.clone(), work, owner, rect(rest)));
        }
    }
    cases
}

/// #2135 (7-Zip File Manager's Options sheet opened at the top of the
/// screen): Windows does not centre a sheet on its owner. Its top left is
/// 16 right of and below the owner's, kept inside the work area (4 above
/// its bottom), whatever the sheet's size, modal or modeless, pages given
/// as PSH_PROPSHEETPAGE or handles, PSCB_PRECREATE moving it or not; with
/// no owner it is at a default cascade place 26 apart.
#[test]
fn a_sheet_goes_16_below_and_right_of_its_owner_kept_in_the_work_area() {
    let cases = psh2135_cases();
    assert_eq!(cases.len(), 20, "ten cases, modal and modeless");
    for (name, work, owner, shown) in cases {
        let size = (shown.width(), shown.height());
        let cascade = shown.left / 26;
        assert_eq!(sheet_place(owner, size, work, cascade), (shown.left, shown.top), "{name}: owner {owner:?}");
        if owner.is_none() {
            assert_eq!((shown.left % 26, shown.left), (0, shown.top), "{name}: a cascade place");
        }
    }
}

/// `place_sheet` moves the laid-out sheet there: over a normal owner, a
/// minimized one (at the work area's corner, as Windows' owner at -32000)
/// and none.
#[test]
fn a_laid_out_sheet_is_moved_to_its_owners_corner() {
    const OWNER: u32 = 0x300;
    const SHEET: u32 = 0x500;
    for (minimized, owner) in [(false, OWNER), (true, OWNER), (false, 0)] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: OWNER, style: 0x00CF_0000, x: 200, y: 150, width: 600, height: 400, visible: true, minimized, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: SHEET, parent: owner, class: "#32770".into(), style: 0x80C8_0084, x: 323, y: 200, width: 354, height: 303, visible: true, ..Default::default() });
        }
        place_sheet(&ctx, &mut memory, SHEET, owner);
        let shared = ctx.shared.borrow();
        let work = user::work_area(&shared.gui);
        let sheet = shared.gui.window(SHEET).unwrap();
        let want = match (owner, minimized) {
            (0, _) => (work.left + 26 * 2, work.top + 26 * 2),
            (_, true) => (work.left, work.top),
            _ => (216, 166),
        };
        assert_eq!((sheet.x, sheet.y, sheet.width, sheet.height), (want.0, want.1, 354, 303), "minimized {minimized}, owner {owner:#x}");
    }
}
