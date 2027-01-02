//! Window creation: styles, CreateWindowEx and what a window is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Parameters of `CreateWindowExA`.
#[derive(Clone, Debug, Default)]
pub struct CreateParams {
    pub ex_style: u32,
    pub class: String,
    pub class_va: u32,
    pub title: Vec<u8>,
    pub title_va: u32,
    pub style: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub parent: u32,
    pub menu: u32,
    pub instance: u32,
    pub param: u32,
    /// Made by a W function (CreateWindowExW, a Unicode dialog's
    /// template): IsWindowUnicode of a built-in control (#675).
    pub wide: bool,
    /// The title as UTF-16 (a dialog template's), when it says more than
    /// `title` (#677).
    pub title_wide: Option<Vec<u16>>,
    /// A program's CreateWindowEx: its class's name, title, hMenu,
    /// hInstance and lpParam whole, for the CREATESTRUCT (#2063). None
    /// for OTW's own windows, whose values fit.
    pub whole: Option<WholeCreate>,
    /// Made from a dialog template (the dialog, its controls): its
    /// CREATESTRUCT names its title and class (`create_names`, #2261).
    pub from_template: bool,
    /// The resource ordinal a template gave for its title.
    pub title_ordinal: Option<u16>,
}

/// CreateWindowEx's pointer-sized values as a 64-bit program gave them
/// (a 64-bit program's may be above 4 GiB).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WholeCreate {
    pub class: u64,
    pub title: u64,
    pub menu: u64,
    pub instance: u64,
    pub param: u64,
}

/// A window's style as GetWindowLong(GWL_STYLE) gives it: the bits OTW
/// keeps apart (WS_VISIBLE, WS_DISABLED, WS_MAXIMIZE, WS_MINIMIZE) in.
/// A window minimized from maximized has WS_MINIMIZE alone (#1855,
/// `minmax1855.c`: `max=0` while minimized, `max=1` once restored).
pub fn full_style(window: &GuestWindow) -> u32 {
    window.style
        | if style_visible(window) { WS_VISIBLE } else { 0 }
        | if window.disabled { WS_DISABLED } else { 0 }
        | if window.maximized && !window.minimized { WS_MAXIMIZE } else { 0 }
        | if window.minimized { WS_MINIMIZE } else { 0 }
}

/// A drop-down combo box's list (ComboLBox), which Windows makes a
/// WS_CHILD of the desktop and OTW keeps as a popup owned by the combo's
/// window (so that it shows above it). What a program asks of it is
/// Windows' (#995: Windows Server 2022 and 2025, user940.c `994` and
/// `995`, run 50504955567): GetParent and GA_PARENT the desktop, GA_ROOT
/// the list, GA_ROOTOWNER the desktop, no owner (GW_OWNER,
/// GWLP_HWNDPARENT), style 44808041 (WS_CHILD | WS_CLIPSIBLINGS |
/// WS_BORDER | the list's), ex style WS_EX_TOOLWINDOW, and while it is
/// dropped WS_VISIBLE and WS_EX_TOPMOST.
pub fn desktop_child(window: &GuestWindow) -> bool {
    window.style & WS_POPUP != 0 && window.style & WS_CHILD == 0 && window.control.combo_of != 0 && window.class.eq_ignore_ascii_case("ComboLBox")
}

/// GetWindowLong(GWL_STYLE): [`full_style`], a drop-down combo's list's
/// WS_CHILD where OTW keeps WS_POPUP ([`desktop_child`]).
pub fn reported_style(window: &GuestWindow) -> u32 {
    if desktop_child(window) {
        (full_style(window) & !WS_POPUP) | WS_CHILD
    } else {
        full_style(window)
    }
}

/// GetWindowLong(GWL_EXSTYLE): a dropped combo's list is topmost
/// ([`desktop_child`]).
pub fn reported_ex_style(window: &GuestWindow) -> u32 {
    if desktop_child(window) && window.visible {
        window.ex_style | WS_EX_TOPMOST
    } else {
        window.ex_style
    }
}

/// WS_EX_WINDOWEDGE as CreateWindowEx and SetWindowLong(GWL_EXSTYLE)
/// put it (#953, scripts/windows-oracle/user940.c, run 50496517569):
/// there exactly when the style has WS_DLGFRAME or WS_THICKFRAME or the
/// ex style WS_EX_DLGMODALFRAME, whatever was asked; CreateWindowEx's
/// CREATESTRUCT says it already in HCBT_CREATEWND.
pub fn with_window_edge(style: u32, ex_style: u32) -> u32 {
    if style & (WS_DLGFRAME | WS_THICKFRAME) != 0 || ex_style & WS_EX_DLGMODALFRAME != 0 {
        ex_style | WS_EX_WINDOWEDGE
    } else {
        ex_style & !WS_EX_WINDOWEDGE
    }
}

/// The styles CreateWindowEx gives a window before WM_NCCREATE (#953,
/// run 50496517569): one neither WS_POPUP nor WS_CHILD gets WS_CAPTION
/// and WS_CLIPSIBLINGS, and with its caption WS_EX_WINDOWEDGE (style 0
/// is 04c00000, ex style 100); a WS_POPUP one (WS_CHILD | WS_POPUP too)
/// WS_CLIPSIBLINGS; a child nothing.
pub fn made_styles(style: u32, ex_style: u32) -> (u32, u32) {
    if style & WS_POPUP != 0 {
        (style | WS_CLIPSIBLINGS, ex_style)
    } else if style & WS_CHILD == 0 {
        (style | WS_CAPTION | WS_CLIPSIBLINGS, ex_style | WS_EX_WINDOWEDGE)
    } else {
        (style, ex_style)
    }
}

/// WM_CANCELMODE.
pub const WM_CANCELMODE: u32 = 0x001F;

/// WM_STYLECHANGING and WM_STYLECHANGED.
pub const WM_STYLECHANGING: u32 = 0x007C;
pub const WM_STYLECHANGED: u32 = 0x007D;

/// SetWindowLong(GWL_STYLE or GWL_EXSTYLE) as Windows does it (#634):
/// the window is sent WM_STYLECHANGING(index, STYLESTRUCT{old, new}) and
/// takes the styleNew it leaves (WS_MINIMIZE kept while minimized,
/// WS_EX_TOPMOST left as it is: SetWindowPos's alone),
/// then WM_STYLECHANGED with the old and the new. The old style, or None
/// for no such window.
pub fn set_style(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: i32, value: u32) -> Option<u32> {
    let (old, desktop_child) = {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd)?;
        let old = if index == -16 { reported_style(window) } else { reported_ex_style(window) };
        (old, desktop_child(window))
    };
    // STYLESTRUCT: two DWORDs in both layouts.
    let block = scratch(ctx, 8);
    let mut new = value;
    if block != 0 {
        let _ = memory.write_u32(block, old);
        let _ = memory.write_u32(block + 4, value);
        send(ctx, memory, hwnd, WM_STYLECHANGING, index as u32, block);
        new = memory.read_u32(block + 4).unwrap_or(value);
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let Some(window) = shared.gui.window_mut(hwnd) else {
            free_scratch(ctx, block);
            return None;
        };
        if index == -16 {
            if window.minimized {
                new |= WS_MINIMIZE;
            }
            // (A top-level window keeps WS_CLIPSIBLINGS, a WS_POPUP
            // one too with WS_CHILD, #953.)
            if new & WS_CHILD == 0 || new & WS_POPUP != 0 {
                new |= WS_CLIPSIBLINGS;
            }
            // (A combo's list kept a popup, as it said WS_CHILD, #995.)
            let kept = if desktop_child && new & (WS_CHILD | WS_POPUP) == WS_CHILD { (new & !WS_CHILD) | WS_POPUP } else { new };
            window.style = kept & !(WS_VISIBLE | WS_DISABLED | WS_MAXIMIZE | WS_MINIMIZE);
            // (The bit as given, with no message of a show or a hide:
            // #2303, vis2303.c `setwindowlong`.)
            redraw::set_style_visible(window, new & WS_VISIBLE != 0);
            window.disabled = new & WS_DISABLED != 0;
        } else {
            new = (new & !WS_EX_TOPMOST) | (window.ex_style & WS_EX_TOPMOST);
            // (WS_EX_WINDOWEDGE as the style says, #953.)
            new = with_window_edge(window.style, new);
            // (WS_EX_LAYERED set on a window that shows, or cleared from
            // one given a look: it stays on the screen as it is. Set on
            // a hidden one, as WPF does for a popup, it shows nothing
            // until it is given a look, #2120.)
            let (was, now) = (window.ex_style & crate::win32::see_through::WS_EX_LAYERED != 0, new & crate::win32::see_through::WS_EX_LAYERED != 0);
            if was != now && window.layering.is_some() == was && (was || window.visible) {
                window.layering = Some(crate::win32::see_through::AS_IT_WAS);
            }
            match (was, now) {
                (true, false) => window.layered_attributes.style_cleared(),
                (false, true) => window.layered_attributes.style_set(window.visible),
                _ => {}
            }
            window.ex_style = new;
        }
        window.nc_dirty = true;
    }
    if block != 0 {
        let _ = memory.write_u32(block, old);
        let _ = memory.write_u32(block + 4, new);
        send(ctx, memory, hwnd, WM_STYLECHANGED, index as u32, block);
        free_scratch(ctx, block);
    }
    Some(old)
}

/// RegisterWindowMessage (and RegisterClipboardFormat): one atom per
/// name without case; the first registration's spelling is the one
/// GetClipboardFormatName gives back (#520).
pub fn register_message(ctx: &ApiContext, name: &str) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let index = match shared.gui.atoms.iter().position(|a| a.eq_ignore_ascii_case(name)) {
        Some(index) => index,
        None => {
            shared.gui.atoms.push(name.to_string());
            shared.gui.atoms.len() - 1
        }
    };
    0xC000 + index as u32
}

/// Allocate a scratch block of guest memory for message structures.
pub fn scratch(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

pub fn free_scratch(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

pub fn create_window(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    params: CreateParams,
) -> u32 {
    ensure_builtin_classes(ctx);
    // An MDI child made by CreateWindowEx (WS_EX_MDICHILD, an MDICLIENT
    // parent) is made as WM_MDICREATE makes it (#1057).
    if !mdi::take_making(ctx) && params.ex_style & mdi::WS_EX_MDICHILD != 0 && mdi::is_client(ctx, params.parent) {
        return mdi::create_window_ex(ctx, memory, params);
    }
    let CreateParams {
        ex_style,
        class,
        style,
        parent,
        ..
    } = params.clone();
    // (After SetProcessDefaultLayout(LAYOUT_RTL) a window made with no
    // parent or owner is mirrored, #811.)
    let ex_style = rtl::with_process_layout(ex_style, parent, &class, ctx.shared.borrow().ext.find::<rtl::ProcessLayout>().copied().unwrap_or_default());
    let ex_style = with_window_edge(style, ex_style);
    let (class_record, work) = {
        let shared = ctx.shared.borrow();
        (class_lookup::class_for_window(&shared.gui, &class, params.instance).cloned(), work_area(&shared.gui))
    };
    // (A native comctl32 of the diagnosis mode registers its classes when
    // first one is missing, #2198.)
    let class_record = class_record.or_else(|| {
        crate::win32::native_dlls::register_native_common_controls(ctx, memory).then(|| class_lookup::class_for_window(&ctx.shared.borrow().gui, &class, params.instance).cloned()).flatten()
    });
    let Some(class_record) = class_record else {
        eprintln!("[user] CreateWindowExA: unknown class {class:?}");
        ctx.shared.borrow_mut().last_error = 1407; // ERROR_CANNOT_FIND_WND_CLASS
        return 0;
    };
    let child = style & WS_CHILD != 0;
    if child && parent == 0 {
        return 0;
    }
    let (mut x, mut y, mut width, mut height) = (params.x, params.y, params.width, params.height);
    let combo = combo_class(ctx, &class_record.name, class_record.wndproc);
    // (What a drop-down combo box is made with past its field is its
    // list's room, #861.)
    let mut drop_height = 0;
    if let Some(closed) = closed_combo_height(ctx, 0, combo, style) {
        drop_height = height.saturating_sub(closed).max(0);
        height = closed;
    }
    // (A scroll bar control's alignment styles and a size box: #859.)
    if class_record.name.eq_ignore_ascii_case("ScrollBar") && width != CW_USEDEFAULT {
        let thick = frame_metrics(&ctx.shared.borrow().gui).scroll_width();
        (x, y, width, height) = scrollinfo::control_rect(style, (x, y, width, height), thick);
    }
    if !child {
        let cascade = {
            let shared = ctx.shared.borrow();
            shared
                .gui
                .windows
                .iter()
                .filter(|w| w.parent == 0 && w.style & WS_CAPTION != 0)
                .count() as i32
                % 8
        };
        // (From the work area's corner, three quarters of its width and
        // of its height less 28, as Windows Server 2022 and 2025 place
        // one: 768 x 525 of 1024 x 728, 543 x 354 of 200 100 924 600 from
        // 280,152; scripts/windows-oracle/spi1590.c round `wa`, #1540.)
        if x == CW_USEDEFAULT {
            x = work.left + 24 + cascade * 26;
            y = work.top + 16 + cascade * 26;
        }
        if width == CW_USEDEFAULT {
            width = (work.width() * 3 / 4).min(800);
            height = ((work.height() - 28) * 3 / 4).min(600);
        }
        if y == CW_USEDEFAULT {
            y = work.top + 16 + cascade * 26;
        }
    } else {
        if x == CW_USEDEFAULT {
            x = 0;
            y = 0;
        }
        if width == CW_USEDEFAULT {
            width = 0;
            height = 0;
        }
    }
    let menu_handle = if !child && params.menu == 0 && class_record.menu.wide != 0 {
        crate::win32::dlls::registry::menu().load_menu(ctx, &mut *memory, class_record.instance, class_record.menu.wide)
    } else if !child {
        params.menu
    } else {
        0
    };
    let (owner, parent_hwnd) = if child {
        (0, parent)
    } else {
        let owner = if parent != 0 {
            let own = ctx.shared.borrow().gui.top_level_for(parent);
            // Another process's child window: the window it is in, as with
            // one of ours (Firefox's file dialogs are given a hidden child
            // of its window, #3080).
            own.unwrap_or_else(|| crate::win32::kobj::with(|k| k.embed.root(parent)))
        } else {
            0
        };
        (owner, 0)
    };

    // (An ANSI edit's text is in the input code page, #696.)
    let input_code_page = crate::win32::unicode::input_code_page(ctx);
    let hwnd = {
        let mut shared = ctx.shared.borrow_mut();
        let hwnd = shared.new_hwnd();
        let wndproc = class_record.wndproc;
        let is_edit = class.eq_ignore_ascii_case("edit");
        if is_edit {
            shared.gui.edit_hwnd = hwnd;
        }
        let ex_style = crate::win32::gdi::mirror::inherited_ex_style(ex_style, style, shared.gui.window(parent_hwnd).map(|p| p.ex_style));
        let (style, ex_style) = if is_edit { rtl::edit_styles(style, ex_style) } else { (style, ex_style) };
        // An edit made with WS_BORDER and no client edge has no border
        // of the window's: it drops the style, its client area is the
        // whole window, and it draws the line itself (#862: Windows'
        // says style 50000080 and a client area 150 x 24 for one made
        // 150 x 24 with WS_BORDER; with WS_EX_CLIENTEDGE too it keeps
        // the style, 50800080, and has 144 x 18. Run 50366315121.)
        let edit_border = is_edit && style & WS_CAPTION == WS_BORDER && ex_style & WS_EX_CLIENTEDGE == 0;
        let style = if edit_border { style & !WS_BORDER } else { style };
        // The title as UTF-16: a template's, or CreateWindowExW's whole
        // (#668, #677).
        let title_units = params.title_wide.clone().or_else(|| match &shared.gui.wide_arg {
            Some((ansi, units)) if *ansi == params.title => Some(units.clone()),
            _ => None,
        });
        // (A window's thread is a GUI thread, whoever made the window
        // for it: #879.)
        crate::win32::tid::became_gui(memory.current_thread());
        // Its DPI awareness: its thread's now (#23).
        let context = crate::win32::dpi::thread_context(&shared, memory.current_thread());
        shared.gui.ext.get_mut::<crate::win32::dpi::WindowContexts>().0.insert(hwnd, context);
        let has_scroll = style & (WS_HSCROLL | WS_VSCROLL) != 0;
        let window = GuestWindow {
            hwnd,
            metrics: frame_metrics(&shared.gui),
            thread: memory.current_thread(),
            class: class_record.name.clone(),
            class_id: class_record.id,
            combo,
            title: match &title_units {
                Some(units) => String::from_utf16_lossy(units),
                None => crate::win32::unicode::ansi_to_string(&params.title),
            },
            parent: parent_hwnd,
            unlinked: child,
            x,
            y,
            width: width.clamp(0, WINDOW_SIZE_LARGEST),
            height: height.clamp(0, WINDOW_SIZE_LARGEST),
            style: style & !(WS_VISIBLE | WS_MAXIMIZE | WS_MINIMIZE),
            // (A child of a mirrored window is mirrored, #805; an edit
            // turns its right-to-left styles round instead, #821.)
            ex_style,
            wndproc,
            owner,
            id: if child { params.menu } else { 0 },
            menu: menu_handle,
            instance: params.instance,
            extra: vec![0; class_record.wnd_extra.min(4096) as usize],
            disabled: style & WS_DISABLED != 0,
            nc_dirty: true,
            scroll: if has_scroll { [(0, 100, 0, 0); 2] } else { [(0, 0, 0, 0); 2] },
            scroll_info: has_scroll,
            text: match (&title_units, is_edit) {
                (Some(units), true) => crate::win32::unicode::wide_to_cp(if params.wide { crate::win32::unicode::ACP } else { input_code_page }, units),
                (None, true) => params.title.clone(),
                _ => Vec::new(),
            },
            // (CreateWindowExW's text whole, #668.)
            control: crate::win32::ControlState {
                wide: match &title_units {
                    Some(units) if is_edit => units.clone(),
                    _ => Vec::new(),
                },
                code_page: if is_edit && !params.wide { input_code_page } else { 0 },
                border: edit_border,
                drop_height,
                ..Default::default()
            },
            wide_created: params.wide,
            ..GuestWindow::default()
        };
        if child {
            // New child windows go to the bottom of their siblings' z-order.
            let position = shared
                .gui
                .windows
                .iter()
                .position(|w| w.parent == parent_hwnd && w.style & WS_CHILD != 0)
                .unwrap_or(shared.gui.windows.len());
            shared.gui.windows.insert(position, window);
            // (Another process learns by it which window it is in, #2464.)
            let pid = shared.pid;
            crate::win32::kobj::with(|k| k.embed.note_parent(pid, hwnd, parent_hwnd));
        } else {
            shared.gui.windows.push(window);
            if shared.gui.main_hwnd == 0 && style & WS_CAPTION == WS_CAPTION {
                shared.gui.main_hwnd = hwnd;
            }
        }
        if !child {
            ensure_surface(&mut shared, hwnd);
            // (A menu bar too narrow for its items: its rows, #897.)
            crate::win32::dlls::registry::menu().sync_bar_rows(&mut shared, hwnd);
        }
        hwnd
    };
    // Other processes' GetWindowThreadProcessId names this thread (#111).
    let thread = memory.current_thread();
    if thread != 0 {
        crate::win32::kobj::with(|k| k.set_window_thread(hwnd, thread));
    }
    // Other processes' FindWindow finds a top-level window (#120).
    if !child {
        let window = crate::win32::kobj::TopLevel {
            hwnd,
            pid: ctx.shared.borrow().pid,
            class: class_record.name.clone(),
            // (A W caller's title whole, #677.)
            title: ctx.shared.borrow().gui.window(hwnd).map(|w| w.title.clone()).unwrap_or_default(),
            message_only: parent == HWND_MESSAGE,
            owned: owner != 0 && parent != HWND_MESSAGE,
        };
        crate::win32::kobj::with(|k| k.add_top_level(window));
    }
    // The process's first window loads the theme: IsAppThemed is 1 from
    // its WM_NCCREATE on (theme1082, #1082).
    crate::win32::theme::window_made(ctx);

    // CREATESTRUCT in guest memory, in the process's layout, followed by
    // the CBT_CREATEWND that points to it (OTW's scratch memory, below
    // 4 GiB).
    // (A template's window: its names after them, `create_names`.)
    let names = params.from_template.then(|| create_names::template_names(&params.title, params.title_ordinal, &class_record.name));
    let cs = scratch(ctx, 112 + names.as_ref().map_or(0, |names| names.bytes.len() as u32));
    let cs_view = crate::win32::x64::View::new(memory, &crate::win32::x64::CREATESTRUCT, cs);
    let fields = [
        params.param,
        params.instance,
        if child { params.menu } else { menu_handle },
        parent,
        height as u32,
        width as u32,
        y as u32,
        x as u32,
        style,
        params.title_va,
        params.class_va,
        ex_style,
    ];
    for (index, value) in fields.iter().enumerate() {
        cs_view.set(memory, index, *value);
    }
    // A 64-bit program's values whole (lpCreateParams #283; hInstance,
    // a child's id, the names #2063); OTW's own lpCreateParams and names
    // zero-extended, its handles as they were.
    match params.whole {
        Some(whole) => {
            cs_view.set_wide(memory, 0, whole.param);
            cs_view.set_wide(memory, 1, whole.instance);
            if child {
                cs_view.set_wide(memory, 2, whole.menu);
            }
            cs_view.set_wide(memory, 9, whole.title);
            cs_view.set_wide(memory, 10, whole.class);
        }
        None => {
            cs_view.set_wide(memory, 0, u64::from(params.param));
            cs_view.set_wide(memory, 9, u64::from(params.title_va));
            cs_view.set_wide(memory, 10, u64::from(params.class_va));
        }
    }
    if let Some(names) = names.filter(|_| cs != 0) {
        let _ = memory.write_bytes(cs + 112, &names.bytes);
        cs_view.set_wide(memory, 9, u64::from(cs + 112 + names.name));
        cs_view.set_wide(memory, 10, u64::from(cs + 112 + names.class));
    }

    // WH_CBT HCBT_CREATEWND lets MFC subclass the window before WM_NCCREATE.
    let cbt = cs + crate::win32::x64::CREATESTRUCT.size(memory.ptr_size() == 8);
    let cbt_view = crate::win32::x64::View::new(memory, &crate::win32::x64::CBT_CREATEWND, cbt);
    // (Both in OTW's scratch memory, below 4 GiB: lpcs zero-extended.)
    cbt_view.set_wide(memory, 0, u64::from(cs));
    cbt_view.set(memory, 1, 0);
    if let Some(result) = call_hooks(ctx, memory, WH_CBT, HCBT_CREATEWND, hwnd, u64::from(cbt)) {
        if result != 0 {
            destroy_window_record(ctx, hwnd);
            free_scratch(ctx, cs);
            return 0;
        }
    }
    if memory.stopping() {
        free_scratch(ctx, cs);
        return 0;
    }
    // The styles it has from WM_NCCREATE on, CREATESTRUCT still saying
    // what was asked (#953).
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        (window.style, window.ex_style) = made_styles(window.style, window.ex_style);
    }

    // Its size, held between its track sizes: WM_GETMINMAXINFO is the
    // first message of a window with a sizing frame or neither WS_POPUP
    // nor WS_CHILD, after the hook; CREATESTRUCT still says the size
    // asked for (#925).
    if let Some((min, max)) = ask_min_max(ctx, memory, hwnd) {
        let mut shared = ctx.shared.borrow_mut();
        let resized = shared.gui.window_mut(hwnd).is_some_and(|window| {
            let frames = 2 * window.metrics.frame_width(window.style, window.ex_style);
            let held = held_size((window.width, window.height), min, max, (frames, frames));
            let resized = held != (window.width, window.height);
            (window.width, window.height) = held;
            resized
        });
        if resized && !child {
            ensure_surface(&mut shared, hwnd);
            crate::win32::dlls::registry::menu().sync_bar_rows(&mut shared, hwnd);
        }
    }
    if memory.stopping() || !is_window(ctx, hwnd) {
        free_scratch(ctx, cs);
        return 0;
    }
    if send(ctx, memory, hwnd, WM_NCCREATE, 0, cs) == 0 {
        send(ctx, memory, hwnd, WM_NCDESTROY, 0, 0);
        destroy_window_record(ctx, hwnd);
        free_scratch(ctx, cs);
        return 0;
    }
    // Among its parent's children from here on, not in its WM_NCCREATE
    // yet (nccreate2797.c, #2797).
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.unlinked = false;
    }
    calc_nc_size(ctx, memory, hwnd);
    ncinside::ask(ctx, memory, hwnd, None);
    if send(ctx, memory, hwnd, WM_CREATE, 0, cs) as i32 == -1 {
        destroy_window(ctx, memory, hwnd);
        free_scratch(ctx, cs);
        return 0;
    }
    free_scratch(ctx, cs);
    if !is_window(ctx, hwnd) {
        return 0;
    }
    // Its first WM_SIZE and WM_MOVE: a child's and a WS_POPUP window's
    // here; an overlapped window's (neither) when ShowWindow first shows
    // it, `show_window_as`. (#860: Windows Server 2022 and 2025, run
    // 50366315121.)
    if sized_when_made(style) {
        let (cw, ch) = {
            let shared = ctx.shared.borrow();
            shared.gui.window(hwnd).map(client_extent).unwrap_or((0, 0))
        };
        send(ctx, memory, hwnd, WM_SIZE, 0, make_long(cw, ch));
        // (Where its client area starts, in a mirrored parent in device
        // units: #822.)
        let (x, y) = client_move_point(&ctx.shared.borrow().gui, hwnd).unwrap_or((x, y));
        send(ctx, memory, hwnd, WM_MOVE, 0, make_long(x, y));
    }
    if child && ex_style & WS_EX_NOPARENTNOTIFY == 0 {
        let id = params.menu;
        send(
            ctx,
            memory,
            parent,
            WM_PARENTNOTIFY,
            make_long(WM_CREATE as i32, id as i32),
            hwnd,
        );
    }
    if style & WS_MAXIMIZE != 0 {
        show_window(ctx, memory, hwnd, 3);
    } else if style & WS_VISIBLE != 0 {
        show_window(ctx, memory, hwnd, 5);
    }
    hwnd
}

/// The geometry of another process's window (None: one of ours, or not
/// a window).
pub(super) fn foreign_geometry(ctx: &ApiContext, hwnd: u32) -> Option<crate::win32::embed::Geometry> {
    crate::win32::xmsg::other_process(ctx, hwnd)?;
    crate::win32::embed::geometry_of(hwnd)
}

pub fn is_window(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd == DESKTOP_HWND || ctx.shared.borrow().gui.window(hwnd).is_some()
}

/// Whether `hwnd` names no window at all: not one of this process, not
/// another process's, not the desktop, and not HWND_BROADCAST (0xFFFF,
/// or -1 as Windows also takes it).
pub fn names_no_window(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd != HWND_BROADCAST && hwnd != u32::MAX && !is_window(ctx, hwnd) && crate::win32::xmsg::other_process(ctx, hwnd).is_none()
}

/// The process and thread a window belongs to ((0, 0): no such window).
/// Another process's window is known by its process only (its thread is
/// given as 1, the first).
pub fn window_owner(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    let shared = ctx.shared.borrow();
    if let Some(window) = shared.gui.window(hwnd) {
        let thread = if window.thread == 0 { shared.main_thread } else { window.thread };
        return (shared.pid, thread);
    }
    if hwnd == DESKTOP_HWND {
        return (shared.pid, shared.main_thread);
    }
    let me = shared.pid;
    drop(shared);
    // The thread that made it (#111), as its process noted it; thread ids
    // are system-wide (`tid`).
    match crate::win32::kobj::with(|k| k.window_process(hwnd).filter(|&pid| pid != me && k.running(pid)).map(|pid| (pid, k.window_thread(hwnd)))) {
        Some((pid, thread)) => (pid, thread.unwrap_or_else(|| crate::win32::tid::first_thread(pid))),
        None => (0, 0),
    }
}

/// For tests: [`destroy_window_record`].
#[cfg(test)]
pub fn testing_destroy_window_record(ctx: &ApiContext, hwnd: u32) {
    destroy_window_record(ctx, hwnd);
}

pub(super) fn destroy_window_record(ctx: &ApiContext, hwnd: u32) {
    super::ime::window_gone(ctx, hwnd);
    crate::win32::kobj::remove_window(hwnd);
    crate::win32::sandbox::shellwindow::window_destroyed(hwnd);
    let mut shared = ctx.shared.borrow_mut();
    // Its hot keys go with it (#2438).
    crate::win32::hotkey::window_destroyed(shared.pid, hwnd);
    crate::win32::tell::session::window_destroyed(shared.pid, hwnd);
    forget_messages(&mut shared.gui, hwnd);
    shared.gui.windows.retain(|w| w.hwnd != hwnd);
    shared.gdi.surfaces.remove(&hwnd);
    shared.gdi.layers.retain(|&top, layer| top != hwnd && layer.window != hwnd);
    shared.gui.timers.retain(|t| t.hwnd != hwnd);
    // The caret it owns goes with it, as on Windows (#630).
    end_caret(&mut shared.gui, hwnd);
    // Its notification-area icons go with it.
    shared.gui.forget_tray_window(hwnd);
    shared.gui.mark_dirty();
}
