//! More of COMCTL32: image lists, the toolbar (`ToolbarWindow32`), the
//! status bar (`msctls_statusbar32`), window subclassing
//! (`SetWindowSubclass`), and the icon drawing USER32 functions image lists
//! build on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::{
    kernel::pe::ImportName,
    win32::{
        gdi::{self, sys_color},
        gfx::{Rect, Rgb, Surface},
        icon::{draw_image, icon_image, IconImage},
        read_cstr, unicode, user, ApiContext, ApiOutcome, GuestMemory,
    },
};

const WM_COMMAND: u32 = 0x0111;
const WM_NOTIFY: u32 = 0x004E;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "InitCommonControls" => 0,
        "ImageList_GetImageCount" | "ImageList_Destroy" | "ImageList_Read" => 1,
        "ImageList_Write" => 2,
        "ImageList_WriteEx" => 3,
        "ImageList_ReadEx" => 4,
        "ImageList_SetImageCount" | "ImageList_Remove" | "ImageList_SetBkColor" => 2,
        "ImageList_GetBkColor" => 1,
        "ImageList_Add" | "ImageList_AddMasked" | "ImageList_ReplaceIcon" | "ImageList_GetIconSize"
        | "RemoveWindowSubclass" | "ImageList_GetIcon" | "ImageList_SetIconSize" | "ImageList_GetImageInfo" => 3,
        "ImageList_Replace" | "SetWindowSubclass" | "DefSubclassProc" | "CreateStatusWindowW"
        | "CreateStatusWindowA" | "DrawIcon" | "GetWindowSubclass" => 4,
        "ImageList_Create" => 5,
        "ImageList_Draw" => 6,
        "DrawIconEx" => 9,
        "ImageList_DrawEx" => 10,
        "CreateToolbarEx" => 13,
        "CreateUpDownControl" => 12,
        "GetIconInfo" => 2,
        "OTW_SubclassProc" | "OTW_ToolbarProc" | "OTW_StatusProc" => 4,
        _ => return None,
    })
}

/// COMCTL32 functions exported only by ordinal.
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("comctl32.dll") {
        return None;
    }
    Some(match ordinal {
        16 => "CreateUpDownControl",
        17 => "InitCommonControls",
        410 => "SetWindowSubclass",
        411 => "GetWindowSubclass",
        412 => "RemoveWindowSubclass",
        413 => "DefSubclassProc",
        _ => return None,
    })
}

// ── Image lists ─────────────────────────────────────────────────────────

/// An image list: equal-sized images with transparency (`None` pixels).
#[derive(Clone, Debug)]
pub struct ImageList {
    pub width: i32,
    pub height: i32,
    pub images: Vec<IconImage>,
    /// `ILC_*` flags it was made with (`ILC_MASK`, the colour depth).
    pub flags: u32,
    /// The images it was made room for (`ImageList_Create`'s `cInitial`).
    pub initial: u32,
    /// How many images' room it grows by, rounded up to 4 as Windows
    /// does (`cGrow`).
    pub grow: u32,
    /// The images it has room for (`cMaxImage`), grown as Windows grows
    /// it: an image list stream records it and sizes its bitmaps by it.
    pub max: u32,
    /// Its background colour (`CLR_NONE`: none).
    pub background: u32,
    /// The images overlays 1 to 4 are (-1: none).
    pub overlays: [i16; 4],
}

/// `CLR_NONE`.
pub const CLR_NONE: u32 = 0xFFFF_FFFF;

impl Default for ImageList {
    fn default() -> Self {
        Self { width: 0, height: 0, images: Vec::new(), flags: 0, initial: 0, grow: 4, max: 1, background: CLR_NONE, overlays: [-1; 4] }
    }
}

impl ImageList {
    /// A list as `ImageList_Create(cx, cy, flags, initial, grow)` makes it.
    pub fn new(width: i32, height: i32, flags: u32, initial: u32, grow: u32) -> Self {
        let initial = initial.min(0xFFFF);
        let grow = (grow.max(1).min(256) + 3) & !3;
        Self { width, height, flags, initial, grow, max: initial + 1, ..Self::default() }
    }

    /// Make room for `adding` more images, as Windows grows its bitmaps:
    /// when they would reach `max`, by `max(adding, grow)` and one more.
    pub fn reserve(&mut self, adding: usize) {
        let adding = adding.min(u32::MAX as usize / 4) as u32;
        let count = self.images.len().min(u32::MAX as usize / 4) as u32;
        if count + adding >= self.max {
            self.max = self.max.saturating_add(adding.max(self.grow)).saturating_add(1);
        }
    }

    /// Add images at the end: the index of the first.
    pub fn push(&mut self, images: Vec<IconImage>) -> usize {
        self.reserve(images.len());
        let first = self.images.len();
        self.images.extend(images);
        first
    }

    /// Remove every image: room for `grow` stays.
    pub fn clear(&mut self) {
        self.images.clear();
        self.max = self.grow;
    }

    /// A blank (see-through) image of the list's size.
    pub fn blank(&self) -> IconImage {
        IconImage { width: self.width, height: self.height, pixels: vec![None; self.width.max(0) as usize * self.height.max(0) as usize] }
    }
}

/// A process's image lists, by handle (in its state: `SharedState::ext`).
pub type ImageLists = HashMap<u32, ImageList>;

/// Image list handles share the GDI handle space but live here.
const IMAGE_LIST_BASE: u32 = 0x00A1_0000;

/// The most pixels an image list's images have in all: 16 Mi. Its
/// image size and count are the program's (a count of 4 Gi, or images of
/// 64 Ki a side, were made at once, #350).
const IMAGE_LIST_PIXELS: usize = 16 << 20;

/// Whether `count` images of `width` by `height` may be kept.
fn images_fit(width: i32, height: i32, count: usize) -> bool {
    let area = width.max(0) as usize * height.max(0) as usize;
    area.max(1).checked_mul(count).is_some_and(|n| n <= IMAGE_LIST_PIXELS) && area <= IMAGE_LIST_PIXELS
}

fn new_image_list(ctx: &ApiContext, width: i32, height: i32) -> u32 {
    add_image_list(ctx, ImageList::new(width, height, 0, 0, 4))
}

/// Give `list` a handle (0 if its images could not be kept).
pub fn add_image_list(ctx: &ApiContext, list: ImageList) -> u32 {
    if !images_fit(list.width, list.height, list.images.len().max(1)) {
        return 0;
    }
    let mut shared = ctx.shared.borrow_mut();
    let handle = IMAGE_LIST_BASE + shared.alloc_handle();
    shared.ext.get_mut::<ImageLists>().insert(handle, list);
    handle
}

/// Cut a bitmap into images of the list's size; `transparent` is the colour
/// shown as see-through, or the mask bitmap decides.
fn split(list: &ImageList, colour: &Surface, mask: Option<&Surface>, transparent: Option<Rgb>) -> Vec<IconImage> {
    let (w, h) = (list.width.max(1), list.height.max(1));
    let count = (colour.width / w).max(if colour.width > 0 { 1 } else { 0 });
    (0..count)
        .map(|index| {
            let mut pixels = Vec::with_capacity((w * h) as usize);
            for y in 0..h {
                for x in 0..w {
                    let sx = index * w + x;
                    let value = colour.get(sx, y).unwrap_or(0);
                    let hidden = match (mask, transparent) {
                        (Some(mask), _) => mask.get(sx, y).is_some_and(|m| m & 0xFF_FFFF != 0),
                        (None, Some(key)) => value == key,
                        _ => false,
                    };
                    pixels.push((!hidden).then_some(value));
                }
            }
            IconImage { width: w, height: h, pixels }
        })
        .collect()
}

// ── Subclassing ─────────────────────────────────────────────────────────

/// A window's subclass chain over its original procedure.
#[derive(Clone, Debug, Default)]
pub struct Subclasses {
    original: u32,
    /// (procedure, id, reference data), the most recent last; the id and
    /// the data are pointer-sized (a 64-bit program's whole, #283).
    chain: Vec<(u32, u64, u64)>,
    /// Chain positions of the calls in progress, innermost last.
    active: Vec<usize>,
}

fn call_level(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    level: Option<usize>,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    let (entry, original) = {
        let shared = ctx.shared.borrow();
        let Some(subclasses) = shared.gui.ext.get::<crate::win32::comctl32::Controls>().subclasses.get(&hwnd) else {
            return 0;
        };
        (level.and_then(|l| subclasses.chain.get(l).copied()), subclasses.original)
    };
    let Some((proc_va, id, data)) = entry else {
        return user::call_wndproc(ctx, memory, original, hwnd, msg, wparam, lparam);
    };
    if let Some(subclasses) = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.get_mut(&hwnd) {
        subclasses.active.push(level.unwrap_or(0));
    }
    // OTW's own subclass procedures (an up-down's buddy, #635).
    if ctx.procs.get(&proc_va).is_some_and(|name| name == "OTW_UpDownBuddyProc") {
        let result = crate::win32::updown::buddy_proc(ctx, memory, hwnd, msg, wparam, lparam, data as u32);
        if let Some(subclasses) = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.get_mut(&hwnd) {
            subclasses.active.pop();
        }
        return result;
    }
    // Subclass procedures of Unicode windows receive Unicode messages.
    let wide = unicode::is_unicode_proc(ctx, original);
    let call = |memory: &mut dyn GuestMemory, wparam: u32, lparam: u32| {
        // A 64-bit program's wParam and lParam whole (#283).
        let (wparam, lparam) = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam);
        let result = memory.call_guest_wide(proc_va, &[u64::from(hwnd), u64::from(msg), wparam, lparam, id, data]).unwrap_or(0);
        crate::win32::x64::give_back(ctx, result)
    };
    let result = if wide {
        unicode::convert_message(ctx, memory, true, hwnd, msg, wparam, lparam, call)
    } else {
        call(memory, wparam, lparam)
    };
    if let Some(subclasses) = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.get_mut(&hwnd) {
        subclasses.active.pop();
    }
    result
}

/// The procedure of a subclassed window: the newest subclass first.
pub fn subclass_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let top = ctx.shared.borrow().gui.ext.get::<crate::win32::comctl32::Controls>().subclasses.get(&hwnd).map(|s| s.chain.len().checked_sub(1));
    match top {
        Some(level) => call_level(ctx, memory, hwnd, level, msg, wparam, lparam),
        None => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

pub fn def_subclass_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // (The borrow goes before the window's own procedure runs: it was
    // alive across it, and DefWindowProc's own borrow failed, #387.)
    let found = ctx.shared.borrow().gui.ext.get::<crate::win32::comctl32::Controls>().subclasses.get(&hwnd).map(|s| (s.active.last().copied(), s.original));
    let Some((current, original)) = found else {
        return user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    };
    let next = current.and_then(|c| c.checked_sub(1));
    // The caller speaks Unicode if the window does; the next level expects
    // the system's ANSI form.
    if unicode::is_unicode_proc(ctx, original) {
        unicode::convert_message(ctx, memory, false, hwnd, msg, wparam, lparam, |memory, wparam, lparam| {
            call_level(ctx, memory, hwnd, next, msg, wparam, lparam)
        })
    } else {
        call_level(ctx, memory, hwnd, next, msg, wparam, lparam)
    }
}

pub fn set_subclass(ctx: &ApiContext, hwnd: u32, proc_va: u32, id: u64, data: u64) -> u32 {
    let thunk = ctx.builtin_proc("OTW_SubclassProc");
    let mut shared = ctx.shared.borrow_mut();
    let Some(current) = shared.gui.window(hwnd).map(|w| w.wndproc) else {
        return 0;
    };
    let subclasses = shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.entry(hwnd).or_insert_with(|| Subclasses { original: current, ..Default::default() });
    match subclasses.chain.iter_mut().find(|(p, i, _)| *p == proc_va && *i == id) {
        Some(entry) => entry.2 = data,
        None => subclasses.chain.push((proc_va, id, data)),
    }
    if let Some(window) = shared.gui.window_mut(hwnd) {
        window.wndproc = thunk;
    }
    1
}

pub fn remove_subclass(ctx: &ApiContext, hwnd: u32, proc_va: u32, id: u64) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(subclasses) = shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.get_mut(&hwnd) else {
        return 0;
    };
    let before = subclasses.chain.len();
    subclasses.chain.retain(|(p, i, _)| !(*p == proc_va && *i == id));
    let removed = subclasses.chain.len() != before;
    if subclasses.chain.is_empty() && subclasses.active.is_empty() {
        let original = subclasses.original;
        shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().subclasses.remove(&hwnd);
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.wndproc = original;
        }
    }
    u32::from(removed)
}

// ── Toolbar ─────────────────────────────────────────────────────────────

const TBSTATE_CHECKED: u8 = 0x01;
const TBSTATE_PRESSED: u8 = 0x02;
const TBSTATE_ENABLED: u8 = 0x04;
const TBSTATE_HIDDEN: u8 = 0x08;
const BTNS_SEP: u8 = 0x01;
const BTNS_CHECK: u8 = 0x02;
const BTNS_GROUP: u8 = 0x04;
const BTNS_DROPDOWN: u8 = 0x08;
const BTNS_WHOLEDROPDOWN: u8 = 0x80;
const TBSTYLE_EX_DRAWDDARROWS: u32 = 0x1;
const TBN_DROPDOWN: u32 = -710i32 as u32;
const CCS_NORESIZE: u32 = 0x4;
const CCS_NOPARENTALIGN: u32 = 0x8;
const CCS_NODIVIDER: u32 = 0x40;
const DROPDOWN_ARROW: i32 = 12;

#[derive(Clone, Debug, Default)]
struct Button {
    image: i32,
    command: u32,
    state: u8,
    style: u8,
    data: u32,
    /// Its label, as UTF-16 (a W program's whole, #717).
    text: Vec<u16>,
}

#[derive(Clone, Debug)]
pub struct Toolbar {
    buttons: Vec<Button>,
    image_list: u32,
    hot_list: u32,
    disabled_list: u32,
    /// The list TB_ADDBITMAP fills when no image list was set.
    own_list: u32,
    button_size: (i32, i32),
    bitmap_size: (i32, i32),
    ex_style: u32,
    parent: u32,
    pressed: Option<usize>,
    /// TB_ADDSTRING's strings, as UTF-16.
    strings: Vec<Vec<u16>>,
    indent: i32,
}

impl Default for Toolbar {
    fn default() -> Self {
        Self {
            buttons: Vec::new(),
            image_list: 0,
            hot_list: 0,
            disabled_list: 0,
            own_list: 0,
            button_size: (23, 22),
            bitmap_size: (16, 15),
            ex_style: 0,
            parent: 0,
            pressed: None,
            strings: Vec::new(),
            indent: 0,
        }
    }
}

fn with_toolbar<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Toolbar) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().toolbars.entry(hwnd).or_default())
}

/// TBBUTTON: iBitmap, idCommand, fsState, fsStyle, reserved bytes (2 in a
/// 32-bit process, 6 in a 64-bit one), dwData, iString.
const TBBUTTON: crate::win32::x64::Layout = {
    use crate::win32::x64::F::*;
    crate::win32::x64::Layout::new(&[D, D, B, B, AlignP, P, P])
};

fn button_size(memory: &dyn GuestMemory) -> u32 {
    if memory.ptr_size() == 8 { 32 } else { 20 }
}

/// TBBUTTONINFO: cbSize, dwMask, idCommand, iImage, fsState, fsStyle, cx,
/// lParam, pszText, cchText.
const TBBUTTONINFO: crate::win32::x64::Layout = {
    use crate::win32::x64::F::*;
    crate::win32::x64::Layout::new(&[D, D, D, D, B, B, W, P, P, D])
};

/// A string argument of an A or W message as UTF-16 (none below 0x10000).
fn read_units(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> Vec<u16> {
    if va < 0x10000 {
        Vec::new()
    } else if wide {
        unicode::read_wstr(memory, va)
    } else {
        unicode::ansi_to_wide(&read_cstr(memory, va))
    }
}

/// Text into an A or W message's buffer of `capacity` characters, cut to
/// it: UTF-16 for W, the code page's for A. Returns the characters
/// written (without the NUL).
fn write_units(memory: &mut dyn GuestMemory, va: u32, capacity: usize, text: &[u16], wide: bool) -> usize {
    if va == 0 || capacity == 0 {
        return 0;
    }
    if wide {
        let count = text.len().min(capacity - 1);
        unicode::write_wide(memory, va, &text[..count], true);
        count
    } else {
        let mut bytes = unicode::wide_to_ansi(text);
        bytes.truncate(capacity - 1);
        let count = bytes.len();
        bytes.push(0);
        let _ = memory.write_bytes(va, &bytes);
        count
    }
}

fn read_button(memory: &mut dyn GuestMemory, va: u32, wide: bool, strings: &[Vec<u16>]) -> Button {
    let v = crate::win32::x64::View::new(memory, &TBBUTTON, va);
    let string = v.get32(memory, 6);
    let (image, command, state, style, data) =
        (v.get32(memory, 0), v.get32(memory, 1), v.get32(memory, 2) as u8, v.get32(memory, 3) as u8, v.get32(memory, 5));
    let text = if string >= 0x10000 {
        read_units(memory, string, wide)
    } else {
        strings.get(string as usize).cloned().unwrap_or_default()
    };
    Button { image: image as i32, command, state, style, data, text }
}

fn button_width(toolbar: &Toolbar, button: &Button) -> i32 {
    if button.style & BTNS_SEP != 0 {
        return if button.image > 0 { button.image } else { 8 };
    }
    let arrow = button.style & BTNS_DROPDOWN != 0 && toolbar.ex_style & TBSTYLE_EX_DRAWDDARROWS != 0;
    toolbar.button_size.0 + if arrow { DROPDOWN_ARROW } else { 0 }
}

/// Button rectangles in client coordinates (hidden buttons are empty),
/// wrapping onto more rows when the toolbar is too narrow.
fn layout(toolbar: &Toolbar, width: i32, top: i32) -> Vec<Rect> {
    let mut x = toolbar.indent;
    let mut y = top;
    let (_, h) = toolbar.button_size;
    toolbar
        .buttons
        .iter()
        .map(|button| {
            if button.state & TBSTATE_HIDDEN != 0 {
                return Rect::new(x, y, x, y);
            }
            let w = button_width(toolbar, button);
            if x + w > width && x > toolbar.indent && button.style & BTNS_SEP == 0 && width > 0 {
                x = toolbar.indent;
                y += h;
            }
            let rect = Rect::new(x, y, x + w, y + h);
            x += w;
            rect
        })
        .collect()
}

fn client(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let shared = ctx.shared.borrow();
    shared
        .gui
        .window(hwnd)
        .map(|window| {
            let (l, t, r, b) = user::nc_insets(window);
            (window.width - l - r, window.height - t - b)
        })
        .unwrap_or((0, 0))
}

fn style_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0)
}

fn toolbar_top(ctx: &ApiContext, hwnd: u32) -> i32 {
    if style_of(ctx, hwnd) & CCS_NODIVIDER != 0 { 0 } else { 2 }
}

fn rects(ctx: &ApiContext, hwnd: u32) -> Vec<Rect> {
    let width = client(ctx, hwnd).0;
    let top = toolbar_top(ctx, hwnd);
    with_toolbar(ctx, hwnd, |toolbar| layout(toolbar, width, top))
}

fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

fn notify_parent(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(hwnd);
    let parent = shared.gui.ext.get::<crate::win32::comctl32::Controls>().toolbars.get(&hwnd).map(|t| t.parent).filter(|p| *p != 0);
    (parent.or(window.map(|w| w.parent)).unwrap_or(0), window.map(|w| w.id).unwrap_or(0))
}

/// Toolbars size themselves to the top of their parent.
fn auto_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let style = style_of(ctx, hwnd);
    if style & (CCS_NORESIZE | CCS_NOPARENTALIGN) != 0 {
        invalidate(ctx, hwnd);
        return;
    }
    let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
    let width = client(ctx, parent).0;
    let rects = {
        let top = toolbar_top(ctx, hwnd);
        with_toolbar(ctx, hwnd, |toolbar| layout(toolbar, width, top))
    };
    let button_height = with_toolbar(ctx, hwnd, |t| t.button_size.1);
    let bottom = rects.iter().map(|r| r.bottom).max().unwrap_or(toolbar_top(ctx, hwnd) + button_height);
    let height = bottom + 2;
    user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, width, height, 0x4 | 0x10);
    invalidate(ctx, hwnd);
}

fn index_of(ctx: &ApiContext, hwnd: u32, command: u32) -> Option<usize> {
    with_toolbar(ctx, hwnd, |toolbar| toolbar.buttons.iter().position(|b| b.command == command))
}

fn paint_toolbar(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let toolbar = with_toolbar(ctx, hwnd, |t| t.clone());
    let rects = rects(ctx, hwnd);
    let (width, height) = client(ctx, hwnd);
    let divider = style_of(ctx, hwnd) & CCS_NODIVIDER == 0;
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            p.fill(Rect::new(0, 0, width, height), sys_color(15));
            if divider {
                p.hline(0, width, 0, sys_color(16));
                p.hline(0, width, 1, sys_color(20));
            }
            for (button, rect) in toolbar.buttons.iter().zip(&rects) {
                if rect.is_empty() {
                    continue;
                }
                if button.style & BTNS_SEP != 0 {
                    let x = rect.left + rect.width() / 2 - 1;
                    p.vline(x, rect.top + 1, rect.bottom - 1, sys_color(16));
                    p.vline(x + 1, rect.top + 1, rect.bottom - 1, sys_color(20));
                    continue;
                }
                let down = button.state & (TBSTATE_PRESSED | TBSTATE_CHECKED) != 0;
                if button.state & TBSTATE_CHECKED != 0 {
                    p.fill(rect.inflate(-1, -1), 0xE0E0E0);
                }
                if down {
                    p.edge(*rect, sys_color(16), sys_color(16), sys_color(20), sys_color(20));
                }
                if button.style & BTNS_DROPDOWN != 0 && toolbar.ex_style & TBSTYLE_EX_DRAWDDARROWS != 0 {
                    let ax = rect.right - DROPDOWN_ARROW + 3;
                    let ay = rect.top + rect.height() / 2 - 1;
                    for i in 0..3 {
                        p.hline(ax + i, ax + 5 - i, ay + i, if button.state & TBSTATE_ENABLED != 0 { 0 } else { sys_color(16) });
                    }
                }
            }
        });
    }
    // Images through the DC, centred in their buttons.
    for (button, rect) in toolbar.buttons.iter().zip(&rects) {
        if rect.is_empty() || button.style & BTNS_SEP != 0 || button.image < 0 {
            continue;
        }
        let enabled = button.state & TBSTATE_ENABLED != 0;
        let list = if !enabled && toolbar.disabled_list != 0 {
            toolbar.disabled_list
        } else if toolbar.image_list != 0 {
            toolbar.image_list
        } else {
            toolbar.own_list
        };
        let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).and_then(|l| l.images.get(button.image as usize).cloned());
        if let Some(image) = image {
            let arrow = if button.style & BTNS_DROPDOWN != 0 && toolbar.ex_style & TBSTYLE_EX_DRAWDDARROWS != 0 { DROPDOWN_ARROW } else { 0 };
            let shift = i32::from(button.state & (TBSTATE_PRESSED | TBSTATE_CHECKED) != 0);
            let x = rect.left + (rect.width() - arrow - image.width) / 2 + shift;
            let y = rect.top + (rect.height() - image.height) / 2 + shift;
            draw_image(ctx, memory, hdc, x, y, &image, None, !enabled && list != toolbar.disabled_list);
        }
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

fn add_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, count: u32, info: u32) -> u32 {
    // TBADDBITMAP: hInst, nID (both pointer-sized).
    let size = memory.ptr_size();
    let instance = memory.read_ptr(info).unwrap_or(0);
    let instance = if instance == u64::MAX { u32::MAX } else { instance as u32 };
    let id = memory.read_ptr(info + size).unwrap_or(0) as u32;
    let (bw, bh) = with_toolbar(ctx, hwnd, |t| t.bitmap_size);
    let list = with_toolbar(ctx, hwnd, |t| if t.image_list != 0 { t.image_list } else { t.own_list });
    let list = if list != 0 {
        list
    } else {
        let list = new_image_list(ctx, bw, bh);
        with_toolbar(ctx, hwnd, |t| t.own_list = list);
        list
    };
    let first = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| l.images.len()).unwrap_or(0) as u32;
    if list == 0 || !images_fit(bw, bh, first as usize + count as usize) {
        return u32::MAX;
    }
    // HINST_COMMCTRL's standard bitmaps: blank buttons.
    let bitmap = if instance == u32::MAX {
        0
    } else if instance == 0 {
        id
    } else {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName("LoadBitmapA".into()), &[instance, id], 0)
            .map(|o| o.value)
            .unwrap_or(0)
    };
    let mut images = match gdi::bitmap_pixels(ctx, memory, bitmap) {
        Some(surface) => {
            // Bitmap button images use the top-left grey as see-through.
            let shared = ctx.shared.borrow();
            let template = shared.ext.get::<ImageLists>().get(&list).cloned().unwrap_or_default();
            split(&template, &surface, None, Some(0xC0C0C0))
        }
        None => Vec::new(),
    };
    images.resize(count as usize, IconImage { width: bw, height: bh, pixels: vec![None; bw.max(0) as usize * bh.max(0) as usize] });
    if let Some(l) = ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&list) {
        l.push(images);
    }
    first
}

pub fn toolbar_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let wide_text = matches!(msg, 0x444 | 0x443 | 0x43F | 0x440 | 0x44D | 0x44B);
    match msg {
        0x0001 => {
            // WM_CREATE: the owner is the parent.
            let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
            with_toolbar(ctx, hwnd, |t| t.parent = parent);
            0
        }
        0x0002 => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().toolbars.remove(&hwnd);
            0
        }
        0x000F => {
            paint_toolbar(ctx, memory, hwnd);
            0
        }
        0x0014 => 1,
        // WM_SIZE from the parent: follow it.
        0x0005 => {
            if style_of(ctx, hwnd) & (CCS_NORESIZE | CCS_NOPARENTALIGN) == 0 {
                let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
                let width = client(ctx, parent).0;
                if client(ctx, hwnd).0 != width {
                    auto_size(ctx, memory, hwnd);
                }
            }
            invalidate(ctx, hwnd);
            0
        }
        // WM_LBUTTONDOWN / DBLCLK: press a button.
        0x0201 | 0x0203 => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            let rects = rects(ctx, hwnd);
            let hit = rects.iter().position(|r| r.contains(x, y));
            let Some(index) = hit else { return 0 };
            let button = with_toolbar(ctx, hwnd, |t| t.buttons[index].clone());
            if button.style & BTNS_SEP != 0 || button.state & TBSTATE_ENABLED == 0 {
                return 0;
            }
            let arrow_hit = button.style & BTNS_WHOLEDROPDOWN != 0
                || (button.style & BTNS_DROPDOWN != 0
                    && (with_toolbar(ctx, hwnd, |t| t.ex_style & TBSTYLE_EX_DRAWDDARROWS == 0)
                        || x >= rects[index].right - DROPDOWN_ARROW));
            if arrow_hit {
                // TBN_DROPDOWN with an NMTOOLBAR: header, item, TBBUTTON, text, rect.
                let (parent, id) = notify_parent(ctx, hwnd);
                let block = user::scratch(ctx, 112);
                let r = rects[index];
                // NMTOOLBAR in the process's layout.
                let _ = memory.write_bytes(block, &[0u8; 112]);
                let view = crate::win32::x64::View::new(memory, &crate::win32::x64::NMTOOLBAR, block);
                for (index, value) in [
                    (0, hwnd),
                    (1, id),
                    (2, TBN_DROPDOWN),
                    (3, button.command),
                    (5, button.image as u32),
                    (6, button.command),
                    (7, button.state as u32),
                    (8, button.style as u32),
                    (9, button.data),
                ] {
                    view.set(memory, index, value);
                }
                let _ = gdi::write_rect(memory, view.at(13), r);
                with_toolbar(ctx, hwnd, |t| t.buttons[index].state |= TBSTATE_PRESSED);
                invalidate(ctx, hwnd);
                user::send(ctx, memory, parent, WM_NOTIFY, id, block);
                with_toolbar(ctx, hwnd, |t| {
                    if let Some(b) = t.buttons.get_mut(index) {
                        b.state &= !TBSTATE_PRESSED;
                    }
                });
                invalidate(ctx, hwnd);
                user::free_scratch(ctx, block);
                return 0;
            }
            with_toolbar(ctx, hwnd, |t| {
                t.pressed = Some(index);
                t.buttons[index].state |= TBSTATE_PRESSED;
            });
            ctx.shared.borrow_mut().gui.capture = hwnd;
            invalidate(ctx, hwnd);
            0
        }
        // WM_LBUTTONUP: a click when released over the pressed button.
        0x0202 => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            {
                let mut shared = ctx.shared.borrow_mut();
                if shared.gui.capture == hwnd {
                    shared.gui.capture = 0;
                }
            }
            let Some(index) = with_toolbar(ctx, hwnd, |t| t.pressed.take()) else { return 0 };
            let inside = rects(ctx, hwnd).get(index).is_some_and(|r| r.contains(x, y));
            let command = with_toolbar(ctx, hwnd, |t| {
                let group: Vec<usize> = group_of(t, index);
                let button = &mut t.buttons[index];
                button.state &= !TBSTATE_PRESSED;
                if !inside {
                    return None;
                }
                if button.style & BTNS_CHECK != 0 {
                    if button.style & BTNS_GROUP != 0 {
                        for other in group {
                            t.buttons[other].state &= !TBSTATE_CHECKED;
                        }
                        t.buttons[index].state |= TBSTATE_CHECKED;
                    } else {
                        button.state ^= TBSTATE_CHECKED;
                    }
                }
                Some(t.buttons[index].command)
            });
            invalidate(ctx, hwnd);
            if let Some(command) = command {
                let (parent, _) = notify_parent(ctx, hwnd);
                user::send(ctx, memory, parent, WM_COMMAND, command & 0xFFFF, hwnd);
            }
            0
        }
        // TB_ENABLEBUTTON, TB_CHECKBUTTON, TB_PRESSBUTTON, TB_HIDEBUTTON, TB_INDETERMINATE
        0x401..=0x405 => {
            let Some(index) = index_of(ctx, hwnd, wparam) else { return 0 };
            let bit = [TBSTATE_ENABLED, TBSTATE_CHECKED, TBSTATE_PRESSED, TBSTATE_HIDDEN, 0x10][(msg - 0x401) as usize];
            with_toolbar(ctx, hwnd, |t| {
                let state = &mut t.buttons[index].state;
                if lparam & 0xFFFF != 0 { *state |= bit } else { *state &= !bit }
            });
            if msg == 0x404 {
                auto_size_if_needed(ctx, memory, hwnd);
            }
            invalidate(ctx, hwnd);
            1
        }
        // TB_ISBUTTONENABLED .. TB_ISBUTTONHIGHLIGHTED
        0x409..=0x40E => {
            let Some(index) = index_of(ctx, hwnd, wparam) else { return 0 };
            let bit = [TBSTATE_ENABLED, TBSTATE_CHECKED, TBSTATE_PRESSED, TBSTATE_HIDDEN, 0x10, 0x80][(msg - 0x409) as usize];
            with_toolbar(ctx, hwnd, |t| u32::from(t.buttons[index].state & bit != 0))
        }
        // TB_SETSTATE, TB_GETSTATE
        0x411 => {
            let Some(index) = index_of(ctx, hwnd, wparam) else { return 0 };
            with_toolbar(ctx, hwnd, |t| t.buttons[index].state = lparam as u8);
            invalidate(ctx, hwnd);
            1
        }
        0x412 => index_of(ctx, hwnd, wparam).map(|i| with_toolbar(ctx, hwnd, |t| t.buttons[i].state as u32)).unwrap_or(u32::MAX),
        // TB_ADDBITMAP
        0x413 => add_bitmap(ctx, memory, hwnd, wparam, lparam),
        // TB_ADDBUTTONSA/W, TB_INSERTBUTTONA/W
        0x414 | 0x444 | 0x415 | 0x443 => {
            let strings = with_toolbar(ctx, hwnd, |t| t.strings.clone());
            let wide = msg == 0x444 || msg == 0x443;
            let size = button_size(memory);
            let new: Vec<Button> = if msg == 0x414 || msg == 0x444 {
                (0..wparam.min(1024)).map(|i| read_button(memory, lparam + i * size, wide, &strings)).collect()
            } else {
                vec![read_button(memory, lparam, wide, &strings)]
            };
            with_toolbar(ctx, hwnd, |t| {
                let at = if msg == 0x414 || msg == 0x444 { t.buttons.len() } else { (wparam as usize).min(t.buttons.len()) };
                for (offset, button) in new.into_iter().enumerate() {
                    t.buttons.insert(at + offset, button);
                }
            });
            auto_size_if_needed(ctx, memory, hwnd);
            let _ = wide_text;
            1
        }
        // TB_DELETEBUTTON
        0x416 => {
            let removed = with_toolbar(ctx, hwnd, |t| (wparam as usize) < t.buttons.len() && { t.buttons.remove(wparam as usize); true });
            invalidate(ctx, hwnd);
            u32::from(removed)
        }
        // TB_GETBUTTON
        0x417 => {
            let Some(button) = with_toolbar(ctx, hwnd, |t| t.buttons.get(wparam as usize).cloned()) else { return 0 };
            crate::win32::x64::write_struct(
                memory,
                &TBBUTTON,
                lparam,
                &[button.image as u32, button.command, button.state as u32, button.style as u32, 0, button.data, 0],
            );
            1
        }
        // TB_BUTTONCOUNT, TB_COMMANDTOINDEX
        0x418 => with_toolbar(ctx, hwnd, |t| t.buttons.len() as u32),
        0x419 => index_of(ctx, hwnd, wparam).map(|i| i as u32).unwrap_or(u32::MAX),
        // TB_ADDSTRINGA/W: a resource string or a list of NUL-separated strings.
        0x41C | 0x44D => {
            let wide = msg == 0x44D;
            let mut added = Vec::new();
            if wparam == 0 && lparam >= 0x10000 {
                let mut va = lparam;
                loop {
                    // (Each string's length in its own characters.)
                    let (text, length) = if wide {
                        let units = unicode::read_wstr(memory, va);
                        let length = units.len() as u32 * 2;
                        (units, length)
                    } else {
                        let bytes = read_cstr(memory, va);
                        let length = bytes.len() as u32;
                        (unicode::ansi_to_wide(&bytes), length)
                    };
                    if text.is_empty() || added.len() >= 1024 {
                        break;
                    }
                    va += length + if wide { 2 } else { 1 };
                    added.push(text);
                }
            }
            with_toolbar(ctx, hwnd, |t| {
                let first = t.strings.len() as u32;
                t.strings.extend(added);
                first
            })
        }
        // TB_GETITEMRECT(index), TB_GETRECT(command)
        0x41D | 0x433 => {
            let index = if msg == 0x41D { Some(wparam as usize) } else { index_of(ctx, hwnd, wparam) };
            match index.and_then(|i| rects(ctx, hwnd).get(i).copied()) {
                Some(rect) => {
                    let _ = gdi::write_rect(memory, lparam, rect);
                    1
                }
                None => 0,
            }
        }
        // TB_BUTTONSTRUCTSIZE
        0x41E => 0,
        // TB_SETBUTTONSIZE, TB_SETBITMAPSIZE
        0x41F | 0x420 => {
            let size = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32);
            with_toolbar(ctx, hwnd, |t| {
                if msg == 0x41F {
                    // Never smaller than the images and their padding.
                    t.button_size = (size.0.max(t.bitmap_size.0 + 7), size.1.max(t.bitmap_size.1 + 6));
                } else {
                    t.bitmap_size = size;
                    if t.button_size.0 < size.0 + 7 || t.button_size.1 < size.1 + 6 {
                        t.button_size = (size.0 + 7, size.1 + 7);
                    }
                }
            });
            1
        }
        // TB_AUTOSIZE
        0x421 => {
            auto_size(ctx, memory, hwnd);
            0
        }
        // TB_GETTOOLTIPS, TB_SETTOOLTIPS
        0x423 => 0,
        0x424 => 0,
        // TB_SETPARENT
        0x425 => with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.parent, wparam)),
        // TB_SETROWS, TB_GETROWS
        0x427 => 0,
        0x428 => {
            let rects = rects(ctx, hwnd);
            let tops: std::collections::BTreeSet<i32> = rects.iter().filter(|r| !r.is_empty()).map(|r| r.top).collect();
            tops.len().max(1) as u32
        }
        // TB_SETINDENT
        0x42F => {
            with_toolbar(ctx, hwnd, |t| t.indent = wparam as i32);
            1
        }
        // TB_SETIMAGELIST / GET, hot and disabled lists
        0x430 => with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.image_list, lparam)),
        0x431 => with_toolbar(ctx, hwnd, |t| t.image_list),
        0x434 => with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.hot_list, lparam)),
        0x435 => with_toolbar(ctx, hwnd, |t| t.hot_list),
        0x436 => with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.disabled_list, lparam)),
        0x437 => with_toolbar(ctx, hwnd, |t| t.disabled_list),
        // TB_SETSTYLE, TB_GETSTYLE
        0x438 => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.style = (window.style & 0xFFFF_0000) | (lparam & 0xFFFF);
            }
            invalidate(ctx, hwnd);
            0
        }
        0x439 => style_of(ctx, hwnd) & 0xFFFF,
        // TB_GETBUTTONSIZE
        0x43A => with_toolbar(ctx, hwnd, |t| (t.button_size.0 as u32 & 0xFFFF) | ((t.button_size.1 as u32) << 16)),
        // TB_SETBUTTONWIDTH, TB_SETMAXTEXTROWS
        0x43B | 0x43C => 1,
        // TB_GETBUTTONINFOW/A, TB_SETBUTTONINFOW/A
        0x43F | 0x441 | 0x440 | 0x442 => {
            let wide = msg == 0x43F || msg == 0x440;
            // (In the process's layout: lParam and pszText pointer-sized.)
            let info = crate::win32::x64::View::new(memory, &TBBUTTONINFO, lparam);
            let mask = info.get32(memory, 1);
            let index = if mask & 0x8000_0000 != 0 { Some(wparam as usize) } else { index_of(ctx, hwnd, wparam) };
            let Some(index) = index.filter(|i| with_toolbar(ctx, hwnd, |t| *i < t.buttons.len())) else {
                return u32::MAX;
            };
            if msg == 0x43F || msg == 0x441 {
                let button = with_toolbar(ctx, hwnd, |t| t.buttons[index].clone());
                if mask & 0x20 != 0 {
                    info.set(memory, 2, button.command);
                }
                if mask & 0x1 != 0 {
                    info.set(memory, 3, button.image as u32);
                }
                if mask & 0x4 != 0 {
                    info.set(memory, 4, button.state as u32);
                }
                if mask & 0x8 != 0 {
                    info.set(memory, 5, button.style as u32);
                }
                if mask & 0x40 != 0 {
                    let width = with_toolbar(ctx, hwnd, |t| button_width(t, &button));
                    info.set(memory, 6, width as u32);
                }
                if mask & 0x10 != 0 {
                    info.set(memory, 7, button.data);
                }
                if mask & 0x2 != 0 {
                    let (va, capacity) = (info.get32(memory, 8), info.get32(memory, 9));
                    write_units(memory, va, capacity as usize, &button.text, wide);
                }
                index as u32
            } else {
                let command = info.get32(memory, 2);
                let image = info.get32(memory, 3) as i32;
                let flags = [info.get32(memory, 4) as u8, info.get32(memory, 5) as u8];
                let data = info.get32(memory, 7);
                let text_va = info.get32(memory, 8);
                let text = (mask & 0x2 != 0 && text_va >= 0x10000).then(|| read_units(memory, text_va, wide));
                with_toolbar(ctx, hwnd, |t| {
                    let button = &mut t.buttons[index];
                    if mask & 0x20 != 0 {
                        button.command = command;
                    }
                    if mask & 0x1 != 0 {
                        button.image = image;
                    }
                    if mask & 0x4 != 0 {
                        button.state = flags[0];
                    }
                    if mask & 0x8 != 0 {
                        button.style = flags[1];
                    }
                    if mask & 0x10 != 0 {
                        button.data = data;
                    }
                    if let Some(text) = text {
                        button.text = text;
                    }
                });
                invalidate(ctx, hwnd);
                1
            }
        }
        // TB_GETBUTTONTEXTA/W(command, buffer): the label's length in the
        // message's characters (-1 for no such button); the label into
        // the buffer when one is given.
        0x42D | 0x44B => {
            let Some(index) = index_of(ctx, hwnd, wparam) else { return u32::MAX };
            let text = with_toolbar(ctx, hwnd, |t| t.buttons[index].text.clone());
            let wide = msg == 0x44B;
            let length = if wide { text.len() } else { unicode::wide_to_ansi(&text).len() };
            if lparam != 0 {
                write_units(memory, lparam, length + 1, &text, wide);
            }
            length as u32
        }
        // TB_GETSTRINGA/W(MAKEWPARAM(capacity, index), buffer): a string
        // TB_ADDSTRING added; its length, -1 for none.
        0x45C | 0x45B => {
            let Some(text) = with_toolbar(ctx, hwnd, |t| t.strings.get((wparam >> 16) as usize).cloned()) else { return u32::MAX };
            let wide = msg == 0x45B;
            let capacity = (wparam & 0xFFFF) as usize;
            if lparam != 0 && capacity > 0 {
                return write_units(memory, lparam, capacity, &text, wide) as u32;
            }
            if wide { text.len() as u32 } else { unicode::wide_to_ansi(&text).len() as u32 }
        }
        // TB_GETHOTITEM, TB_SETHOTITEM
        0x447 => u32::MAX,
        0x448 => u32::MAX,
        // TB_GETMAXSIZE
        0x453 => {
            let rects = rects(ctx, hwnd);
            let right = rects.iter().map(|r| r.right).max().unwrap_or(0);
            let bottom = rects.iter().map(|r| r.bottom).max().unwrap_or(0);
            let _ = memory.write_u32(lparam, right as u32);
            let _ = memory.write_u32(lparam + 4, bottom as u32);
            1
        }
        // TB_SETEXTENDEDSTYLE, TB_GETEXTENDEDSTYLE
        0x454 => {
            let old = with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.ex_style, lparam));
            invalidate(ctx, hwnd);
            old
        }
        0x455 => with_toolbar(ctx, hwnd, |t| t.ex_style),
        // TB_SETPADDING, TB_GETPADDING
        0x457 | 0x456 => 0x0006_0007,
        // CCM_SETVERSION, CCM_GETVERSION
        0x2007 | 0x2008 => 5,
        0x400..=0x4FF => 0,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// The checkable buttons in the same group as `index`.
fn group_of(toolbar: &Toolbar, index: usize) -> Vec<usize> {
    let in_group = |b: &Button| b.style & BTNS_GROUP != 0 && b.style & BTNS_CHECK != 0;
    let mut start = index;
    while start > 0 && in_group(&toolbar.buttons[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end + 1 < toolbar.buttons.len() && in_group(&toolbar.buttons[end + 1]) {
        end += 1;
    }
    (start..=end).collect()
}

fn auto_size_if_needed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let height = client(ctx, hwnd).1;
    if height == 0 {
        auto_size(ctx, memory, hwnd);
    } else {
        invalidate(ctx, hwnd);
    }
}

// ── Status bar ──────────────────────────────────────────────────────────

const SBARS_SIZEGRIP: u32 = 0x100;
const SBT_NOBORDERS: u32 = 0x100;
const SBT_OWNERDRAW: u32 = 0x1000;
const STATUS_HEIGHT: i32 = 20;

#[derive(Clone, Debug, Default)]
pub struct StatusBar {
    /// Right edges of the parts (-1: to the end).
    parts: Vec<i32>,
    /// Each part's text, as UTF-16 (a W program's whole, #717), and its
    /// SBT_* flags.
    texts: HashMap<u32, (Vec<u16>, u32)>,
    simple: bool,
    simple_text: Vec<u16>,
}

fn with_status<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut StatusBar) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().status_bars.entry(hwnd).or_default())
}

fn status_rects(ctx: &ApiContext, hwnd: u32) -> Vec<Rect> {
    let (width, height) = client(ctx, hwnd);
    let grip = if style_of(ctx, hwnd) & SBARS_SIZEGRIP != 0 { 14 } else { 0 };
    with_status(ctx, hwnd, |status| {
        if status.simple || status.parts.is_empty() {
            return vec![Rect::new(0, 2, width - grip, height)];
        }
        let mut left = 0;
        status
            .parts
            .iter()
            .map(|&right| {
                let right = if right < 0 { width - grip } else { right.min(width) };
                let rect = Rect::new(left, 2, right, height);
                left = right + 2;
                rect
            })
            .collect()
    })
}

/// Keep the status bar along the bottom of its parent.
fn place_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
    let (width, height) = client(ctx, parent);
    if style_of(ctx, hwnd) & (CCS_NORESIZE | CCS_NOPARENTALIGN) == 0 {
        user::set_window_pos(ctx, memory, hwnd, 0, 0, height - STATUS_HEIGHT, width, STATUS_HEIGHT, 0x4 | 0x10);
    }
    invalidate(ctx, hwnd);
}

fn paint_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let rects = status_rects(ctx, hwnd);
    let status = with_status(ctx, hwnd, |s| s.clone());
    let (width, height) = client(ctx, hwnd);
    let grip = style_of(ctx, hwnd) & SBARS_SIZEGRIP != 0;
    // Each part's text laid out in the face, the characters it lacks
    // linked as TextOutW draws them (#717): a tab centres the text after
    // it, two tabs right-align it.
    let face = crate::win32::gfx::pick_face(13, false);
    let parts: Vec<(u32, usize, crate::win32::ttfont::FaceLine)> = (0..rects.len())
        .map(|index| {
            let (text, flags) = if status.simple { (status.simple_text.clone(), 0) } else { status.texts.get(&(index as u32)).cloned().unwrap_or_default() };
            let tabs = text.iter().take_while(|&&u| u == u16::from(b'\t')).count();
            let shown: Vec<u16> = text[tabs..].iter().map(|&u| if u == u16::from(b'\t') { u16::from(b' ') } else { u }).collect();
            (flags, tabs, crate::win32::ttfont::FaceLine::new(ctx, face, &shown))
        })
        .collect();
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        p.fill(Rect::new(0, 0, width, height), sys_color(15));
        for (rect, (flags, tabs, line)) in rects.iter().zip(&parts) {
            let (flags, tabs) = (*flags, *tabs);
            if flags & SBT_NOBORDERS == 0 {
                p.hline(rect.left, rect.right, rect.top, sys_color(16));
                p.vline(rect.left, rect.top, rect.bottom, sys_color(16));
                p.hline(rect.left, rect.right, rect.bottom - 1, sys_color(20));
                p.vline(rect.right - 1, rect.top, rect.bottom, sys_color(20));
            }
            if flags & SBT_OWNERDRAW != 0 {
                continue;
            }
            let text_width = line.width(face);
            let x = match tabs {
                0 => rect.left + 4,
                1 => rect.left + (rect.width() - text_width) / 2,
                _ => rect.right - 4 - text_width,
            };
            let saved = p.clip.clone();
            p.clip = p.clip.intersect_rect(&rect.inflate(-1, -1).offset(p.ox, p.oy));
            p.line_in(face, x, rect.top + 2, line, sys_color(18));
            p.clip = saved;
        }
        if grip {
            for i in 0..3 {
                let offset = 3 + i * 4;
                for d in 0..2 {
                    let colour = if d == 0 { sys_color(20) } else { sys_color(16) };
                    let o = offset + d;
                    for k in 0..o {
                        p.pixel(width - 2 - o + k, height - 2 - k, colour);
                    }
                }
            }
        }
    });
    drop(shared);
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

pub fn status_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let read_text = |memory: &mut dyn GuestMemory, va: u32, wide: bool| -> Vec<u16> {
        if va < 0x10000 {
            Vec::new()
        } else if wide {
            unicode::read_wstr(memory, va)
        } else {
            unicode::ansi_to_wide(&read_cstr(memory, va))
        }
    };
    match msg {
        0x0001 => {
            place_status(ctx, memory, hwnd);
            0
        }
        0x0002 => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().status_bars.remove(&hwnd);
            0
        }
        // WM_SIZE (the parent forwards its own): follow the parent.
        0x0005 => {
            place_status(ctx, memory, hwnd);
            0
        }
        0x000F => {
            paint_status(ctx, memory, hwnd);
            0
        }
        0x0014 => 1,
        // WM_SETTEXT sets part 0 (a W caller's text whole).
        0x000C => {
            let text = unicode::text_units(ctx, &read_cstr(memory, lparam));
            with_status(ctx, hwnd, |s| s.texts.insert(0, (text, 0)));
            invalidate(ctx, hwnd);
            1
        }
        // SB_SETTEXTA/W
        0x401 | 0x40B => {
            let text = read_text(memory, lparam, msg == 0x40B);
            let part = wparam & 0xFF;
            with_status(ctx, hwnd, |s| {
                if part == 0xFF || s.simple {
                    s.simple_text = text;
                } else {
                    s.texts.insert(part, (text, wparam & 0xFF00 | wparam & 0x1000));
                }
            });
            invalidate(ctx, hwnd);
            1
        }
        // SB_GETTEXTA/W: length in the low word (UTF-16 units for W,
        // the code page's bytes for A), flags in the high word.
        0x402 | 0x40D => {
            let (text, flags) = with_status(ctx, hwnd, |s| s.texts.get(&(wparam & 0xFF)).cloned().unwrap_or_default());
            let length = if msg == 0x40D {
                if lparam != 0 {
                    unicode::write_wide(memory, lparam, &text, true);
                }
                text.len()
            } else {
                let bytes = unicode::wide_to_ansi(&text);
                if lparam != 0 {
                    let _ = memory.write_bytes(lparam, &[&bytes[..], b"\0"].concat());
                }
                bytes.len()
            };
            (length as u32 & 0xFFFF) | (flags << 16)
        }
        // SB_GETTEXTLENGTHA/W
        0x403 | 0x40C => {
            let (text, flags) = with_status(ctx, hwnd, |s| s.texts.get(&(wparam & 0xFF)).cloned().unwrap_or_default());
            let length = if msg == 0x40C { text.len() } else { unicode::wide_to_ansi(&text).len() };
            (length as u32 & 0xFFFF) | (flags << 16)
        }
        // SB_SETPARTS(count, edges)
        0x404 => {
            let count = wparam.min(256);
            let parts: Vec<i32> = (0..count).map(|i| memory.read_u32(lparam + i * 4).unwrap_or(0) as i32).collect();
            with_status(ctx, hwnd, |s| s.parts = parts);
            invalidate(ctx, hwnd);
            1
        }
        // SB_GETPARTS(count, edges)
        0x406 => {
            let parts = with_status(ctx, hwnd, |s| s.parts.clone());
            if lparam != 0 {
                for (i, edge) in parts.iter().take(wparam as usize).enumerate() {
                    let _ = memory.write_u32(lparam + i as u32 * 4, *edge as u32);
                }
            }
            parts.len().max(1) as u32
        }
        // SB_GETBORDERS
        0x407 => {
            for (i, v) in [0u32, 2, 2].iter().enumerate() {
                let _ = memory.write_u32(lparam + i as u32 * 4, *v);
            }
            1
        }
        // SB_SETMINHEIGHT
        0x408 => 1,
        // SB_SIMPLE
        0x409 => {
            with_status(ctx, hwnd, |s| s.simple = wparam != 0);
            invalidate(ctx, hwnd);
            1
        }
        // SB_GETRECT
        0x40A => match status_rects(ctx, hwnd).get(wparam as usize) {
            Some(rect) => {
                let _ = gdi::write_rect(memory, lparam, *rect);
                1
            }
            None => 0,
        },
        // SB_ISSIMPLE
        0x40E => with_status(ctx, hwnd, |s| u32::from(s.simple)),
        // SB_SETICON, SB_SETTIPTEXT, SB_GETICON...
        0x400..=0x4FF => 0,
        // CCM_SETBKCOLOR
        0x2001 => 0xFF00_0000,
        0x2007 | 0x2008 => 5,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

// ── Functions ───────────────────────────────────────────────────────────

/// CreateWindowExA through the USER32 dispatcher, with an ANSI class name.
fn create_window(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    class: &str,
    text: &[u8],
    style: u32,
    parent: u32,
    id: u32,
) -> u32 {
    let strings = user::scratch(ctx, (class.len() + text.len() + 2) as u32);
    let _ = memory.write_bytes(strings, &[class.as_bytes(), b"\0", text, b"\0"].concat());
    let text_va = strings + class.len() as u32 + 1;
    let instance = ctx.image_base;
    let args = [0, strings, text_va, style, 0, 0, 0, 0, parent, id, instance, 0];
    let hwnd = crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName("CreateWindowExA".into()), &args, 0)
        .map(|o| o.value)
        .unwrap_or(0);
    user::free_scratch(ctx, strings);
    hwnd
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    match name {
        "InitCommonControls" => ok(0),
        "OTW_SubclassProc" => ok(subclass_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        "OTW_ToolbarProc" => ok(toolbar_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        "OTW_StatusProc" => ok(status_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        // (hwnd, procedure, id, reference data): the id and the data
        // pointer-sized.
        "SetWindowSubclass" => {
            let (id, data) = (crate::win32::x64::whole(ctx, args[2]), crate::win32::x64::whole(ctx, args[3]));
            ok(set_subclass(ctx, args[0], args[1], id, data))
        }
        "RemoveWindowSubclass" => ok(remove_subclass(ctx, args[0], args[1], crate::win32::x64::whole(ctx, args[2]))),
        "GetWindowSubclass" => {
            let id = crate::win32::x64::whole(ctx, args[2]);
            let data = ctx
                .shared
                .borrow()
                .gui
                .ext
                .get::<crate::win32::comctl32::Controls>()
                .subclasses
                .get(&args[0])
                .and_then(|s| s.chain.iter().find(|(p, i, _)| *p == args[1] && *i == id).map(|e| e.2));
            if args[3] != 0 {
                let _ = memory.write_ptr(args[3], data.unwrap_or(0));
            }
            ok(u32::from(data.is_some()))
        }
        "DefSubclassProc" => ok(def_subclass_proc(ctx, memory, args[0], args[1], args[2], args[3])),
        "ImageList_Write" | "ImageList_WriteEx" | "ImageList_Read" | "ImageList_ReadEx" => {
            crate::win32::imagelist_stream::dispatch(ctx, memory, name, args).and_then(|value| ok(value))
        }
        "ImageList_Create" => ok(add_image_list(ctx, ImageList::new(args[0] as i32, args[1] as i32, args[2], args[3], args[4]))),
        "ImageList_Destroy" => ok(u32::from(ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().remove(&args[0]).is_some())),
        "ImageList_GetImageCount" => ok(ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| l.images.len() as u32).unwrap_or(0)),
        "ImageList_SetImageCount" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(0) };
            if !images_fit(list.width, list.height, args[1] as usize) {
                return ok(0);
            }
            let blank = list.blank();
            list.images.resize(args[1] as usize, blank);
            list.max = args[1] + 1;
            ok(1)
        }
        "ImageList_Remove" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(0) };
            if args[1] as i32 == -1 {
                list.clear();
            } else if (args[1] as usize) < list.images.len() {
                list.images.remove(args[1] as usize);
            }
            ok(1)
        }
        "ImageList_GetIconSize" => {
            let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| (l.width, l.height));
            let Some((w, h)) = size else { return ok(0) };
            let _ = memory.write_u32(args[1], w as u32);
            let _ = memory.write_u32(args[2], h as u32);
            ok(1)
        }
        "ImageList_SetIconSize" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(0) };
            list.width = args[1] as i32;
            list.height = args[2] as i32;
            list.images.clear();
            list.max = list.initial + 1;
            ok(1)
        }
        "ImageList_GetBkColor" => ok(ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map_or(CLR_NONE, |l| l.background)),
        "ImageList_SetBkColor" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(list) = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]) else { return ok(CLR_NONE) };
            ok(std::mem::replace(&mut list.background, args[1]))
        }
        "ImageList_Add" | "ImageList_AddMasked" | "ImageList_Replace" => {
            // Add(list, colour, mask), AddMasked(list, colour, key colour),
            // Replace(list, index, colour, mask)
            let (handle, colour_bitmap, extra) = if name == "ImageList_Replace" { (args[0], args[2], args[3]) } else { (args[0], args[1], args[2]) };
            let Some(template) = ctx.shared.borrow().ext.get::<ImageLists>().get(&handle).cloned() else { return ok(u32::MAX) };
            let Some(colour) = gdi::bitmap_pixels(ctx, memory, colour_bitmap) else { return ok(u32::MAX) };
            let images = if name == "ImageList_AddMasked" {
                split(&template, &colour, None, Some(extra & 0xFF_FFFF))
            } else {
                let mask = if extra != 0 { gdi::bitmap_pixels(ctx, memory, extra) } else { None };
                split(&template, &colour, mask.as_ref(), None)
            };
            let mut shared = ctx.shared.borrow_mut();
            let list = shared.ext.get_mut::<ImageLists>().get_mut(&handle).expect("checked above");
            if name == "ImageList_Replace" {
                let index = args[1] as usize;
                match (images.into_iter().next(), list.images.get_mut(index)) {
                    (Some(image), Some(slot)) => {
                        *slot = image;
                        ok(1)
                    }
                    _ => ok(0),
                }
            } else {
                ok(list.push(images) as u32)
            }
        }
        "ImageList_ReplaceIcon" => {
            // ReplaceIcon(list, index or -1 to add, icon)
            let Some(width) = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| l.width) else { return ok(u32::MAX) };
            let Some(image) = icon_image(ctx, args[2], width) else { return ok(u32::MAX) };
            let mut shared = ctx.shared.borrow_mut();
            let list = shared.ext.get_mut::<ImageLists>().get_mut(&args[0]).expect("checked above");
            let index = args[1] as i32;
            if index < 0 || index as usize >= list.images.len() {
                ok(list.push(vec![image]) as u32)
            } else {
                list.images[index as usize] = image;
                ok(index as u32)
            }
        }
        "ImageList_GetIcon" => {
            // An icon handle made from the image.
            let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).and_then(|l| l.images.get(args[1] as usize).cloned());
            let Some(image) = image else { return ok(0) };
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_handle() | 0x0060_0000;
            shared.gui.icons.insert(handle, crate::win32::icon::Icon { large: image.clone(), small: image });
            ok(handle)
        }
        "ImageList_GetImageInfo" => {
            // IMAGEINFO: no separate bitmaps; the rectangle is the image.
            let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).map(|l| (l.width, l.height));
            let Some((w, h)) = size else { return ok(0) };
            let _ = memory.write_bytes(args[2], &[0u8; 16]);
            let _ = gdi::write_rect(memory, args[2] + 16, Rect::new(0, 0, w, h));
            ok(1)
        }
        "ImageList_Draw" | "ImageList_DrawEx" => {
            // Draw(list, index, dc, x, y, style), DrawEx(list, index, dc, x, y, dx, dy, bk, fg, style)
            let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).and_then(|l| l.images.get(args[1] as usize).cloned());
            let Some(image) = image else { return ok(0) };
            let size = if name == "ImageList_DrawEx" { Some((args[5] as i32, args[6] as i32)) } else { None };
            draw_image(ctx, memory, args[2], args[3] as i32, args[4] as i32, &image, size, false);
            ok(1)
        }
        "DrawIcon" => {
            if let Some(image) = icon_image(ctx, args[3], 32) {
                draw_image(ctx, memory, args[0], args[1] as i32, args[2] as i32, &image, None, false);
            }
            ok(1)
        }
        "DrawIconEx" => {
            // DrawIconEx(dc, x, y, icon, cx, cy, step, background brush, flags)
            let (cx, cy) = (args[4] as i32, args[5] as i32);
            let want = if cx > 0 { cx } else if args[8] & 0x10 != 0 { 32 } else { 32 };
            if let Some(image) = icon_image(ctx, args[3], want) {
                draw_image(ctx, memory, args[0], args[1] as i32, args[2] as i32, &image, Some((cx, cy)), false);
            }
            ok(1)
        }
        "GetIconInfo" => {
            // ICONINFO: fIcon, hotspot, mask and colour bitmaps (64-bit:
            // the bitmaps pointer-sized, at 16 and 24). The icon's own
            // (large) image, not its small one.
            let large = ctx.shared.borrow().gui.icons.get(&args[0]).map(|icon| icon.large.clone());
            let Some(image) = large.or_else(|| icon_image(ctx, args[0], 0)) else { return ok(0) };
            let mut colour = Surface::new(image.width, image.height, 24);
            let mut mask = Surface::new(image.width, image.height, 1);
            for y in 0..image.height {
                for x in 0..image.width {
                    match image.pixels[(y * image.width + x) as usize] {
                        Some(value) => colour.put(x, y, value),
                        None => mask.put(x, y, 0xFF_FFFF),
                    }
                }
            }
            let mask = gdi::insert_bitmap(ctx, mask);
            let colour = gdi::insert_bitmap(ctx, colour);
            let (x, y) = ((image.width / 2) as u32, (image.height / 2) as u32);
            let bytes: Vec<u8> = if memory.ptr_size() == 8 {
                [1, x, y, 0].iter().flat_map(|v| v.to_le_bytes()).chain([u64::from(mask), u64::from(colour)].iter().flat_map(|v| v.to_le_bytes())).collect()
            } else {
                [1, x, y, mask, colour].iter().flat_map(|v| v.to_le_bytes()).collect()
            };
            let _ = memory.write_bytes(args[1], &bytes);
            ok(1)
        }
        "CreateStatusWindowW" | "CreateStatusWindowA" => {
            // CreateStatusWindow(style, text, parent, id)
            let text = read_units(memory, args[1], name.ends_with('W'));
            let hwnd = create_window(ctx, memory, "msctls_statusbar32", &[], args[0], args[2], args[3]);
            if hwnd != 0 && !text.is_empty() {
                with_status(ctx, hwnd, |s| s.texts.insert(0, (text, 0)));
            }
            ok(hwnd)
        }
        "CreateUpDownControl" => ok(crate::win32::updown::create_updown_control(ctx, memory, args)),
        "CreateToolbarEx" => {
            // CreateToolbarEx(parent, style, id, bitmaps, bitmap instance,
            // bitmap id, buttons, button count, button cx, cy, bitmap cx, cy, struct size)
            let hwnd = create_window(ctx, memory, "ToolbarWindow32", &[], args[1], args[0], args[2]);
            if hwnd == 0 {
                return ok(0);
            }
            if args[10] != 0 || args[11] != 0 {
                toolbar_proc(ctx, memory, hwnd, 0x420, 0, (args[10] & 0xFFFF) | (args[11] << 16));
            }
            if args[8] != 0 || args[9] != 0 {
                toolbar_proc(ctx, memory, hwnd, 0x41F, 0, (args[8] & 0xFFFF) | (args[9] << 16));
            }
            if args[3] != 0 {
                let block = user::scratch(ctx, 8);
                let _ = memory.write_u32(block, args[4]);
                let _ = memory.write_u32(block + 4, args[5]);
                toolbar_proc(ctx, memory, hwnd, 0x413, args[3], block);
                user::free_scratch(ctx, block);
            }
            if args[6] != 0 && args[7] != 0 {
                toolbar_proc(ctx, memory, hwnd, 0x414, args[7], args[6]);
            }
            auto_size(ctx, memory, hwnd);
            ok(hwnd)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn get_icon_info_gives_the_icons_own_bitmaps_where_the_process_looks() {
        // A 64-bit program: ICONINFO's bitmaps at 16 and 24 (they were
        // written at 12 and 16, and the colour bitmap read as none); the
        // large image's size, not the small one's (#523).
        use crate::win32::icon::{Icon, IconImage};
        let image = |side: i32| IconImage { width: side, height: side, pixels: vec![Some(0x123456); (side * side) as usize] };
        for ptr in [8u32, 4] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
            let icon = 0x0050_0123;
            ctx.shared.borrow_mut().gui.icons.insert(icon, Icon { large: image(32), small: image(16) });
            assert_eq!(dispatch(&ctx, &mut memory, "GetIconInfo", &[icon, 0x5000]).unwrap().value, 1);
            assert_eq!((memory.read_u32(0x5000), memory.read_u32(0x5004), memory.read_u32(0x5008)), (Some(1), Some(16), Some(16)));
            let (mask, colour) = if ptr == 8 { (0x5010, 0x5018) } else { (0x500C, 0x5010) };
            let colour = memory.read_u32(colour).unwrap();
            assert_ne!(memory.read_u32(mask), Some(0));
            let shared = ctx.shared.borrow();
            let surface = shared.gdi.bitmap_surface(colour).expect("the colour bitmap");
            assert_eq!((surface.width, surface.height), (32, 32), "{ptr}-byte pointers");
        }
    }

    #[test]
    fn bitmaps_split_into_images() {
        let list = ImageList { width: 2, height: 1, ..ImageList::default() };
        let mut strip = Surface::new(4, 1, 24);
        strip.pixels = vec![0xC0C0C0, 0x112233, 0x445566, 0xC0C0C0];
        let images = split(&list, &strip, None, Some(0xC0C0C0));
        assert_eq!(images.len(), 2);
        assert_eq!(images[0].pixels, vec![None, Some(0x112233)]);
        assert_eq!(images[1].pixels, vec![Some(0x445566), None]);
    }

    #[test]
    fn image_lists_hold_no_more_than_their_budget() {
        // #350: ImageList_SetImageCount(4 Gi), and images of 64 Ki a side.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, name, args).unwrap().value;
        assert_eq!(call("ImageList_Create", &[0x1_0000, 0x1_0000, 0, 1, 1]), 0);
        let list = call("ImageList_Create", &[16, 16, 0, 1, 1]);
        assert_ne!(list, 0);
        assert_eq!(call("ImageList_SetImageCount", &[list, u32::MAX]), 0);
        assert_eq!(call("ImageList_GetImageCount", &[list]), 0);
        assert_eq!(call("ImageList_SetImageCount", &[list, 3]), 1);
        assert_eq!(call("ImageList_GetImageCount", &[list]), 3);
        assert!(images_fit(256, 256, 256) && !images_fit(256, 256, 257));
    }

    #[test]
    fn def_subclass_proc_of_a_window_not_subclassed_is_def_window_procs() {
        // DefSubclassProc after RemoveWindowSubclass (the usual end of a
        // subclass's WM_NCDESTROY): DefWindowProc's WM_SETTEXT borrows the
        // process's state mutably, and the lookup's borrow was still alive.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        memory.write_bytes(0x1000, b"title\0");
        let set = dispatch(&ctx, &mut memory, "DefSubclassProc", &[0x1234, 0x000C, 0, 0x1000]).unwrap().value;
        assert_eq!(set, 1);
        assert!(ctx.shared.try_borrow_mut().is_ok());
    }

    #[test]
    fn toolbar_buttons_wrap_and_separators_are_narrow() {
        let mut toolbar = Toolbar::default();
        for style in [0, BTNS_SEP, 0, 0] {
            toolbar.buttons.push(Button { style, state: TBSTATE_ENABLED, ..Default::default() });
        }
        let rects = layout(&toolbar, 60, 2);
        assert_eq!(rects[0], Rect::new(0, 2, 23, 24));
        assert_eq!(rects[1], Rect::new(23, 2, 31, 24));
        assert_eq!(rects[2], Rect::new(31, 2, 54, 24));
        // The fourth does not fit and starts a second row.
        assert_eq!(rects[3], Rect::new(0, 24, 23, 46));
    }

    const NAME: &str = "Zażółć 😀 漢字";

    /// #717: a status bar keeps a W program's text whole (Notepad++'s
    /// SB_SETTEXTW, WM_SETTEXT from SetWindowTextW): SB_GETTEXTW gives it
    /// back with its length in UTF-16 units, SB_GETTEXTA and
    /// SB_GETTEXTLENGTHA the code page's form and its bytes; an A
    /// program's text goes through the code page. Both layouts.
    #[test]
    fn a_status_bar_keeps_w_text_whole() {
        for ptr in [4u32, 8] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
            let hwnd = 0x400;
            let units: Vec<u16> = NAME.encode_utf16().collect();
            let ansi = unicode::wide_to_ansi(&units);
            unicode::write_wide(&mut memory, 0x2_1000, &units, true);
            assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x40B, 1 | 0x100, 0x2_1000), 1, "SB_SETTEXTW");
            let got = status_proc(&ctx, &mut memory, hwnd, 0x40D, 1, 0x2_2000);
            assert_eq!(got, units.len() as u32 | 0x100 << 16, "{ptr}: the length in units, SBT_NOBORDERS");
            assert_eq!(unicode::read_wstr(&mut memory, 0x2_2000), units);
            assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x40C, 1, 0) & 0xFFFF, units.len() as u32, "SB_GETTEXTLENGTHW");
            assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x402, 1, 0x2_3000) & 0xFFFF, ansi.len() as u32, "SB_GETTEXTA");
            assert_eq!(read_cstr(&mut memory, 0x2_3000), ansi);
            assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x403, 1, 0) & 0xFFFF, ansi.len() as u32, "SB_GETTEXTLENGTHA");
            // An A program's text through the code page.
            let _ = memory.write_bytes(0x2_1100, b"Caf\xe9\0");
            status_proc(&ctx, &mut memory, hwnd, 0x401, 0, 0x2_1100);
            status_proc(&ctx, &mut memory, hwnd, 0x40D, 0, 0x2_2000);
            assert_eq!(unicode::read_wstr(&mut memory, 0x2_2000), unicode::ansi_to_wide(b"Caf\xe9"));
            // WM_SETTEXT from a W caller: part 0 whole.
            let _ = memory.write_bytes(0x2_1200, &[&ansi[..], b"\0"].concat());
            ctx.shared.borrow_mut().gui.wide_arg = Some((ansi.clone(), units.clone()));
            status_proc(&ctx, &mut memory, hwnd, 0x000C, 0, 0x2_1200);
            ctx.shared.borrow_mut().gui.wide_arg = None;
            status_proc(&ctx, &mut memory, hwnd, 0x40D, 0, 0x2_2000);
            assert_eq!(unicode::read_wstr(&mut memory, 0x2_2000), units, "{ptr}: WM_SETTEXTW's text whole");
        }
    }

    /// #717: a status bar's part is drawn whole: its text laid out in the
    /// face with what the face lacks linked (`ttfont::FaceLine`), not
    /// through the code page, and centred by that width after a tab.
    #[test]
    fn a_status_bars_parts_are_laid_out_past_the_code_page() {
        let ctx = ApiContext::default();
        let face = crate::win32::gfx::pick_face(13, false);
        let units: Vec<u16> = NAME.encode_utf16().collect();
        let line = crate::win32::ttfont::FaceLine::new(&ctx, face, &units);
        assert!(matches!(line, crate::win32::ttfont::FaceLine::Mixed(_)), "laid out past the code page");
        let plain = crate::win32::ttfont::FaceLine::new(&ctx, face, &unicode::ansi_to_wide(b"Ready"));
        assert_eq!(plain.width(face), face.text_width(b"Ready"));
    }

    /// #717: a toolbar keeps its buttons' labels as UTF-16: a TBBUTTON's
    /// iString (a string, or an index of TB_ADDSTRINGW's), TB_SETBUTTONINFOW;
    /// TB_GETBUTTONTEXTW, TB_GETBUTTONINFOW and TB_GETSTRINGW give them
    /// back whole, the A messages in the code page's form, with lengths in
    /// their own characters. TBBUTTONINFO in the process's layout (its
    /// lParam and pszText pointer-sized). Both layouts.
    #[test]
    fn a_toolbar_keeps_w_labels_whole() {
        for ptr in [4u32, 8] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
            let hwnd = 0x500;
            let units: Vec<u16> = NAME.encode_utf16().collect();
            let other: Vec<u16> = "Żółw ąę.txt".encode_utf16().collect();
            let ansi = unicode::wide_to_ansi(&units);
            // TB_ADDSTRINGW: two strings, double-NUL ended.
            let strings: Vec<u16> = units.iter().chain([&0]).chain(other.iter()).chain([&0, &0]).copied().collect();
            unicode::write_wide(&mut memory, 0x2_1000, &strings, false);
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44D, 0, 0x2_1000), 0, "the first string's index");
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x45B, 64 | 1 << 16, 0x2_1800), other.len() as u32, "{ptr}: TB_GETSTRINGW");
            assert_eq!(unicode::read_wstr(&mut memory, 0x2_1800), other);
            // TB_ADDBUTTONSW: one by a string pointer, one by index 1.
            unicode::write_wide(&mut memory, 0x2_1400, &units, true);
            let size = button_size(&memory);
            for (index, (command, string)) in [(701u32, 0x2_1400u32), (702, 1)].into_iter().enumerate() {
                let at = 0x2_2000 + index as u32 * size;
                crate::win32::x64::write_struct(&mut memory, &TBBUTTON, at, &[u32::MAX - 1, command, TBSTATE_ENABLED as u32, 0, 0, 0, string]);
            }
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x444, 2, 0x2_2000), 1);
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44B, 701, 0x2_3000), units.len() as u32, "{ptr}: TB_GETBUTTONTEXTW");
            assert_eq!(unicode::read_wstr(&mut memory, 0x2_3000), units);
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44B, 702, 0), other.len() as u32, "the length alone");
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x42D, 701, 0x2_3000), ansi.len() as u32, "TB_GETBUTTONTEXTA");
            assert_eq!(read_cstr(&mut memory, 0x2_3000), ansi);
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x44B, 799, 0x2_3000), u32::MAX, "no such button");
            // TB_GETBUTTONINFOW (TBIF_TEXT | TBIF_COMMAND | TBIF_LPARAM).
            let info = 0x2_4000;
            let view = crate::win32::x64::View::new(&memory, &TBBUTTONINFO, info);
            for (field, value) in [(0, TBBUTTONINFO.size(ptr == 8)), (1, 0x2 | 0x20 | 0x10), (8, 0x2_5000), (9, 64)] {
                view.set(&mut memory, field, value);
            }
            toolbar_proc(&ctx, &mut memory, hwnd, 0x43F, 702, info);
            assert_eq!((unicode::read_wstr(&mut memory, 0x2_5000), view.get32(&mut memory, 2)), (other.clone(), 702), "{ptr}: TB_GETBUTTONINFOW");
            toolbar_proc(&ctx, &mut memory, hwnd, 0x441, 702, info);
            assert_eq!(read_cstr(&mut memory, 0x2_5000), unicode::wide_to_ansi(&other), "TB_GETBUTTONINFOA");
            // TB_SETBUTTONINFOW: a new label and lParam where a 64-bit
            // process has them.
            unicode::write_wide(&mut memory, 0x2_5800, &units, true);
            for (field, value) in [(1, 0x2 | 0x10), (7, 0x1234), (8, 0x2_5800)] {
                view.set(&mut memory, field, value);
            }
            toolbar_proc(&ctx, &mut memory, hwnd, 0x440, 702, info);
            let button = with_toolbar(&ctx, hwnd, |t| t.buttons[1].clone());
            assert_eq!((button.text, button.data), (units.clone(), 0x1234), "{ptr}: TB_SETBUTTONINFOW");
        }
    }
}
