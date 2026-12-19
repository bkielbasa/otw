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
        // (Version 6's task dialog, #887.)
        344 => "TaskDialog",
        345 => "TaskDialogIndirect",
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

/// `ILC_MIRROR`: the list's images are drawn unreflected on a mirrored
/// DC.
pub const ILC_MIRROR: u32 = 0x2000;

/// An image turned round left to right.
pub fn reflected(image: &IconImage) -> IconImage {
    let mut pixels = image.pixels.clone();
    for row in pixels.chunks_mut(image.width.max(1) as usize) {
        row.reverse();
    }
    IconImage { pixels, ..image.clone() }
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
    // OTW's own subclass procedures (an up-down's buddy, #635; a
    // tooltip's TTF_SUBCLASS, #729).
    let own = ctx.procs.get(&proc_va).filter(|name| matches!(name.as_str(), "OTW_UpDownBuddyProc" | "OTW_TooltipSubclassProc")).cloned();
    if let Some(name) = own {
        let result = if name == "OTW_UpDownBuddyProc" {
            crate::win32::updown::buddy_proc(ctx, memory, hwnd, msg, wparam, lparam, data as u32)
        } else {
            crate::win32::tooltips::subclass_proc(ctx, memory, hwnd, msg, wparam, lparam, data as u32)
        };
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
const BTNS_AUTOSIZE: u8 = 0x10;
const BTNS_NOPREFIX: u8 = 0x20;
const BTNS_SHOWTEXT: u8 = 0x40;
const BTNS_WHOLEDROPDOWN: u8 = 0x80;
const TBSTATE_INDETERMINATE: u8 = 0x10;
/// TB_MARKBUTTON's highlight (#769).
const TBSTATE_MARKED: u8 = 0x80;
const TBSTYLE_FLAT: u32 = 0x800;
/// NM_CUSTOMDRAW's erase stages around the background (#769).
const TBSTYLE_CUSTOMERASE: u32 = 0x2000;
/// The parent draws the background (#769).
const TBSTYLE_TRANSPARENT: u32 = 0x8000;
const TBSTYLE_LIST: u32 = 0x1000;
const TBSTYLE_EX_DRAWDDARROWS: u32 = 0x1;
const TBSTYLE_EX_MIXEDBUTTONS: u32 = 0x8;
/// The padding around a button's image and label (Wine's DEFPAD_CX/CY,
/// what TB_GETPADDING gives).
const PAD: (i32, i32) = (7, 6);
/// Between a TBSTYLE_LIST button's image and label (DEFLISTGAP).
const LIST_GAP: i32 = 4;
/// A list button's vertical padding without an image (LISTPAD_CY).
const LIST_PAD_CY: i32 = 9;
/// SM_CXEDGE.
const EDGE: i32 = 2;
/// I_IMAGECALLBACK: the parent names the image.
const I_IMAGECALLBACK: i32 = -1;
/// I_IMAGENONE: the button has no image, and in a TBSTYLE_LIST toolbar
/// no room for one.
const I_IMAGENONE: i32 = -2;
const TBN_DROPDOWN: u32 = -710i32 as u32;
/// The hot button is to change (NMTBHOTITEM); a non-zero answer keeps it.
const TBN_HOTITEMCHANGE: u32 = -713i32 as u32;
/// NMTBHOTITEM's dwFlags: why the hot button changes.
const HICF_OTHER: u32 = 0x0;
const HICF_MOUSE: u32 = 0x1;
const HICF_ENTERING: u32 = 0x10;
const HICF_LEAVING: u32 = 0x20;
/// NMTBHOTITEM: NMHDR (a structure of its own), idOld, idNew, dwFlags.
const NMTBHOTITEM: crate::win32::x64::Layout = {
    use crate::win32::x64::F::*;
    crate::win32::x64::Layout::new(&[P, P, D, AlignP, D, D, D])
};
/// NMTBCUSTOMDRAW: NMCUSTOMDRAW (fields 0 to 9), hbrMonoDither,
/// hbrLines, hpenLines, clrText, clrMark, clrTextHighlight, clrBtnFace,
/// clrBtnHighlight, clrHighlightHotTrack, rcText, nStringBkMode,
/// nHLStringBkMode, iListGap.
const NMTBCUSTOMDRAW: crate::win32::x64::Layout = {
    use crate::win32::x64::F::*;
    crate::win32::x64::Layout::new(&[P, P, D, AlignP, D, P, A(4), P, D, P, P, P, P, D, D, D, D, D, D, A(4), D, D, D])
};
const TBCD_TEXT: usize = 13;
const TBCD_MARK: usize = 14;
const TBCD_TEXT_HIGHLIGHT: usize = 15;
const TBCD_BTNFACE: usize = 16;
const TBCD_BTNHIGHLIGHT: usize = 17;
const TBCD_HOTTRACK: usize = 18;
const TBCD_RCTEXT: usize = 19;
const TBCD_STRINGBKMODE: usize = 20;
const TBCD_HLSTRINGBKMODE: usize = 21;
/// The toolbar's own NM_CUSTOMDRAW answers (high word): no edges around
/// buttons, the hot button in clrHighlightHotTrack with clrTextHighlight
/// text, no shift of a pressed one's image and label, no marked look, a
/// disabled label not embossed, no themed background.
const TBCDRF_NOEDGES: u32 = 0x1_0000;
const TBCDRF_HILITEHOTTRACK: u32 = 0x2_0000;
const TBCDRF_NOOFFSET: u32 = 0x4_0000;
const TBCDRF_NOMARK: u32 = 0x8_0000;
const TBCDRF_NOETCHEDEFFECT: u32 = 0x10_0000;
/// The image blended 50 % with the background (#769).
const TBCDRF_BLENDICON: u32 = 0x20_0000;
const TBCDRF_NOBACKGROUND: u32 = 0x40_0000;
/// The parent's text colours even in a themed program (#769).
const TBCDRF_USECDCOLORS: u32 = 0x80_0000;
/// NM_CUSTOMDRAW's erase stages and the answer asking for the second.
const CDDS_PREERASE: u32 = 0x3;
const CDDS_POSTERASE: u32 = 0x4;
const CDRF_NOTIFYPOSTERASE: u32 = 0x40;
/// NMCUSTOMDRAW's uItemState bits a toolbar sets.
const CDIS_SELECTED: u32 = 0x1;
const CDIS_DISABLED: u32 = 0x4;
const CDIS_CHECKED: u32 = 0x8;
const CDIS_HOT: u32 = 0x40;
const CDIS_MARKED: u32 = 0x80;
const CDIS_INDETERMINATE: u32 = 0x100;
/// CCS_TOP, and CCS_NOMOVEY (CCS_BOTTOM is both).
const CCS_TOP: u32 = 0x1;
const CCS_NOMOVEY: u32 = 0x2;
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
    /// Its own width (TBIF_SIZE), 0 for the toolbar's.
    cx: i32,
    /// Its label's width as drawn (its `&` prefixes taken out), in the
    /// toolbar's face (`label_face`).
    label_width: i32,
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
    /// TB_SETMAXTEXTROWS: 0 shows no labels.
    max_text_rows: i32,
    /// TB_SETBUTTONWIDTH's limits (0 or -1: none).
    cx_min: i32,
    cx_max: i32,
    /// The hot button (under the pointer in a flat or themed toolbar,
    /// or TB_SETHOTITEM's), by index (#751).
    hot: Option<usize>,
    /// TB_SETANCHORHIGHLIGHT: the hot button stays when the pointer
    /// leaves the buttons.
    anchor: bool,
    /// TB_SETPADDING's room around a button's image and label (#1040).
    padding: (i32, i32),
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
            // 16 x 16, not the 16 x 15 the documentation names: Windows
            // Server 2022 and 2025, comctl32 version 5 (#1008;
            // `scripts/windows-oracle/bars1008.c`, run 50509578644): a
            // labelled toolbar with no bitmap size given has buttons 38
            // high (16, 6, 1 and a line of 15), one given 16 x 15 37.
            bitmap_size: (16, 16),
            ex_style: 0,
            parent: 0,
            pressed: None,
            strings: Vec::new(),
            indent: 0,
            max_text_rows: 1,
            // (0..0: TB_SETBUTTONWIDTH 0..0 changes nothing, #1028.)
            cx_min: 0,
            cx_max: 0,
            hot: None,
            anchor: false,
            padding: PAD,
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
    // (-1: none.)
    let text = if string == u32::MAX {
        Vec::new()
    } else if string >= 0x10000 {
        read_units(memory, string, wide)
    } else {
        strings.get(string as usize).cloned().unwrap_or_default()
    };
    Button { image: image as i32, command, state, style, data, text, ..Default::default() }
}

/// What a toolbar's layout reads from outside its own state.
#[derive(Clone, Copy, Debug)]
struct Metrics {
    /// TBSTYLE_LIST: labels beside the images, not below them.
    list: bool,
    /// The images' size: the image list's, else TB_SETBITMAPSIZE's.
    bitmap: (i32, i32),
    /// The images in the default list (0: no list, or an empty one).
    images: usize,
    /// The labels' font (WM_SETFONT's, #750).
    font: LabelFont,
    /// A label line's height in it.
    text_height: i32,
    /// TB_SETPADDING's room around the image and label (`PAD` at first).
    pad: (i32, i32),
}

impl Default for Metrics {
    fn default() -> Self {
        Self { list: false, bitmap: (16, 16), images: 0, font: LabelFont::default(), text_height: label_face().height, pad: PAD }
    }
}

/// The face a toolbar's labels are drawn in without WM_SETFONT: the GUI
/// font's (MS Sans Serif 8), with what it lacks linked
/// (`ttfont::FaceLine`).
fn label_face() -> &'static crate::win32::gfx::FontFace {
    crate::win32::gfx::pick_face(13, false)
}

/// The font a control's labels (a toolbar's buttons, a rebar's band
/// headers) are measured and drawn in (#750): the one WM_SETFONT gave it,
/// as Wine's TOOLBAR_SetFont and REBAR_SetFont keep it, else the GUI
/// face. A TrueType font is measured as GetTextExtentPoint32W measures it
/// and drawn as ExtTextOutW draws it (on the paint DC, `draw_on_dc`); a
/// raster one (MS Sans Serif, MS Shell Dlg) in OTW's bitmap face, with
/// what that face lacks linked.
#[derive(Clone, Copy)]
pub(crate) enum LabelFont {
    Face(&'static crate::win32::gfx::FontFace),
    /// (`lines`: its text is DrawText's line, kerned and with the font's
    /// ligatures, drawn and measured so: a toolbar's, `drawn`.)
    TrueType { handle: u32, height: i32, lines: bool },
}

impl core::fmt::Debug for LabelFont {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Face(face) => write!(f, "Face({})", face.height),
            Self::TrueType { handle, height, .. } => write!(f, "TrueType({handle:#x}, {height})"),
        }
    }
}

impl Default for LabelFont {
    fn default() -> Self {
        Self::Face(label_face())
    }
}

impl LabelFont {
    /// The font of a WM_SETFONT handle (0: the default).
    pub(crate) fn of(ctx: &ApiContext, handle: u32) -> Self {
        if handle == 0 {
            return Self::default();
        }
        let shared = ctx.shared.borrow();
        match crate::win32::ttfont::handle_font(&shared, handle) {
            Some(font) => Self::TrueType { handle, height: font.text_metrics().height, lines: false },
            None => Self::Face(shared.gdi.font(handle).face()),
        }
    }

    /// The font of a window's WM_SETFONT.
    pub(crate) fn of_window(ctx: &ApiContext, hwnd: u32) -> Self {
        let handle = ctx.shared.borrow().gui.window(hwnd).map(|w| w.font).unwrap_or(0);
        Self::of(ctx, handle)
    }

    /// The font with its text as DrawText draws and measures it. A
    /// toolbar's button text is (#866: LABELS guest, run 50367668728, in
    /// comctl32 version 5 and 6: "AVATAR To office" in DejaVu Sans 16
    /// inks 127 pixels as DrawTextW's does, TextOutW's 135, and a
    /// TBSTYLE_LIST button is DT_CALCRECT's 128 and 11 wide).
    pub(crate) fn drawn(self) -> Self {
        match self {
            Self::TrueType { handle, height, .. } => Self::TrueType { handle, height, lines: true },
            face => face,
        }
    }

    /// A line's height (tmHeight).
    pub(crate) fn height(&self) -> i32 {
        match self {
            Self::Face(face) => face.height,
            Self::TrueType { height, .. } => *height,
        }
    }

    /// The width of a line of text as drawn.
    pub(crate) fn width(&self, ctx: &ApiContext, units: &[u16]) -> i32 {
        if units.is_empty() {
            return 0;
        }
        match self {
            Self::Face(face) => crate::win32::ttfont::FaceLine::new(ctx, face, units).width(face),
            Self::TrueType { handle, lines: true, .. } => crate::win32::gdi::font_draw_text_width(ctx, *handle, units).unwrap_or(0),
            Self::TrueType { handle, .. } => crate::win32::ttfont::font_text_width(ctx, *handle, units),
        }
    }

    /// A line laid out for the painter (a bitmap face's); None for a
    /// TrueType font, drawn on the DC.
    pub(crate) fn line(&self, ctx: &ApiContext, units: &[u16]) -> Option<crate::win32::ttfont::FaceLine> {
        match self {
            Self::Face(face) => Some(crate::win32::ttfont::FaceLine::new(ctx, face, units)),
            Self::TrueType { .. } => None,
        }
    }

    /// Draw a line of a TrueType font on a paint DC at (x, y) in client
    /// coordinates, cut at `clip`, in an RGB colour.
    pub(crate) fn draw_on_dc(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], colour: Rgb, clip: Rect) {
        let Self::TrueType { handle, lines, .. } = self else { return };
        let saved = {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return };
            std::mem::replace(&mut dc.attrs.font, *handle)
        };
        if *lines {
            crate::win32::gdi::draw_text_line(ctx, memory, hdc, x, y, units, crate::win32::gfx::rgb_to_colorref(colour), Some(clip));
        } else {
            crate::win32::ttfont::draw_text_in(ctx, memory, hdc, x, y, units, crate::win32::gfx::rgb_to_colorref(colour), Some(clip));
        }
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = saved;
        }
    }
}

/// A label as DrawText shows it without DT_NOPREFIX: each `&` taken out,
/// `&&` kept as one (BTNS_NOPREFIX keeps them all). The underline it
/// marks stays hidden, as Windows draws it while keyboard cues are off.
pub(crate) fn shown_label(text: &[u16], no_prefix: bool) -> Vec<u16> {
    if no_prefix {
        return text.to_vec();
    }
    let amp = u16::from(b'&');
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == amp {
            i += 1;
            if i < text.len() {
                out.push(text[i]);
            }
        } else {
            out.push(text[i]);
        }
        i += 1;
    }
    out
}

/// The width of a label as drawn in `font`.
fn label_width(ctx: &ApiContext, font: &LabelFont, text: &[u16], no_prefix: bool) -> i32 {
    font.width(ctx, &shown_label(text, no_prefix))
}

/// Whether a button shows its label (Wine's TOOLBAR_MeasureString): text
/// rows allowed, not hidden, and under TBSTYLE_EX_MIXEDBUTTONS only a
/// BTNS_SHOWTEXT button's.
fn shows_label(toolbar: &Toolbar, button: &Button) -> bool {
    toolbar.max_text_rows > 0
        && button.state & TBSTATE_HIDDEN == 0
        && (toolbar.ex_style & TBSTYLE_EX_MIXEDBUTTONS == 0 || button.style & BTNS_SHOWTEXT != 0)
        && !button.text.is_empty()
}

/// Whether the toolbar has text at all: its buttons are then sized by
/// it; a toolbar of images alone keeps the sizes it was given.
fn has_labels(toolbar: &Toolbar) -> bool {
    !toolbar.strings.is_empty() || toolbar.buttons.iter().any(|b| !b.text.is_empty())
}

/// A button's label size as measured, (0, 0) when it shows none.
fn string_size(toolbar: &Toolbar, button: &Button, m: &Metrics) -> (i32, i32) {
    if shows_label(toolbar, button) { (button.label_width, m.text_height) } else { (0, 0) }
}

/// The widest and tallest label (TOOLBAR_CalcStrings): a toolbar with
/// strings and no buttons yet is a line tall.
fn calc_strings(toolbar: &Toolbar, m: &Metrics) -> (i32, i32) {
    if toolbar.max_text_rows <= 0 {
        return (0, 0);
    }
    let mut size = (0, if toolbar.buttons.is_empty() && !toolbar.strings.is_empty() { m.text_height } else { 0 });
    for button in &toolbar.buttons {
        let (w, h) = string_size(toolbar, button, m);
        size = (size.0.max(w), size.1.max(h));
    }
    size
}

/// A button's size for a label of `string` (TOOLBAR_MeasureButton): in a
/// TBSTYLE_LIST toolbar the label beside the image, else below it.
/// `image_room` is the room a TBSTYLE_LIST button keeps for its image:
/// the image and that gap, or none at all (`None`). Windows' (#886;
/// LABELS guests, run 50394543470, both versions of comctl32, a label
/// 150 wide in DejaVu Sans 16): a BTNS_AUTOSIZE button is 181 wide, its
/// label and 31, with an image list or without one; one whose image is
/// I_IMAGENONE 161, its label and 11; TB_GETBUTTONSIZE's width is 177,
/// the image and the label without the gap between them.
fn measure_button_with(m: &Metrics, string: (i32, i32), has_bitmap: bool, valid_list: bool, image_room: Option<i32>) -> (i32, i32) {
    let (bw, bh) = m.bitmap;
    if m.list {
        let mut cy = (if has_bitmap { bh } else { 0 }).max(string.1);
        cy += if !valid_list { m.pad.1 } else if has_bitmap { m.pad.1 } else { LIST_PAD_CY };
        let mut cx = 2 * EDGE + image_room.map_or(0, |gap| bw + gap);
        if string.0 > 0 {
            cx += string.0 + m.pad.0;
        }
        (cx, cy)
    } else if has_bitmap {
        (m.pad.0 + string.0.max(bw), bh + m.pad.1 + if string.1 > 0 { 1 + string.1 } else { 0 })
    } else {
        (m.pad.0 + (2 * EDGE + string.0).max(bw), string.1 + m.pad.1 + 2)
    }
}

/// The buttons' width as the labels and TB_SETBUTTONWIDTH's limits make
/// it, and their height for labels `rows` lines tall. A TBSTYLE_LIST
/// toolbar showing no label is measured as if its label were as wide as
/// the images, and TB_SETBUTTONWIDTH's limits do not hold without text:
/// Windows Server 2022 and 2025, comctl32 version 5 (#1028;
/// `scripts/windows-oracle/nc1018.c`, run 50516485587): with bitmaps of
/// 20, 40 and 8 WM_SETFONT makes such a toolbar's buttons 51, 91 and 27
/// wide (twice the image, its gap of 4 and the padding of 7), 43 with
/// TB_SETBUTTONWIDTH 60..80.
fn calc_size(toolbar: &Toolbar, m: &Metrics, rows: i32) -> (i32, i32) {
    let mut string = calc_strings(toolbar, m);
    if string.1 > 0 {
        string.1 = m.text_height * rows.max(1);
    }
    if m.list && string.0 == 0 {
        string.0 = m.bitmap.0;
    }
    let (mut cx, cy) = measure_button_with(m, string, true, m.images > 0, Some(0));
    if !has_labels(toolbar) {
        return (cx, cy);
    }
    if toolbar.cx_min >= 0 && cx < toolbar.cx_min {
        cx = toolbar.cx_min;
    }
    if toolbar.cx_max > 0 && cx > toolbar.cx_max {
        cx = toolbar.cx_max;
    }
    (cx, cy)
}

/// How many lines the labels take (#750): one, or with TB_SETMAXTEXTROWS
/// above 1 under the images, as many as the longest label wraps onto at
/// word breaks in the buttons' width (DT_WORDBREAK), up to that many.
fn text_rows(ctx: &ApiContext, toolbar: &Toolbar, m: &Metrics) -> i32 {
    if toolbar.max_text_rows <= 1 || m.list {
        return 1;
    }
    let room = calc_size(toolbar, m, 1).0 - 2 * EDGE;
    toolbar
        .buttons
        .iter()
        .filter(|b| shows_label(toolbar, b))
        .map(|b| wrap_label(ctx, &m.font, &shown_label(&b.text, b.style & BTNS_NOPREFIX != 0), room, toolbar.max_text_rows).len() as i32)
        .max()
        .unwrap_or(1)
        .max(1)
}

/// Size the buttons to their labels (TOOLBAR_CalcToolbar), as the
/// toolbar does when buttons, strings, the text rows, the font or the
/// button width limits change; the labels `rows` lines tall. A toolbar
/// without text keeps its size, but when `bare`: WM_SETFONT,
/// TB_SETMAXTEXTROWS, TB_SETBUTTONWIDTH, TB_SETEXTENDEDSTYLE and
/// TB_ADDSTRING measure it, back to the images and their padding (a
/// TBSTYLE_LIST one's as `calc_size` says), what TB_SETBUTTONSIZE gave
/// gone; unlabelled buttons added do not (#1028; nc1018.c, runs
/// 50516485587 and 50517496642: 30 x 28 given, WM_SETFONT makes them
/// 23 x 22, a TBSTYLE_LIST toolbar's 43 x 22). Returns whether the size
/// changed.
fn calc(toolbar: &mut Toolbar, m: &Metrics, rows: i32, bare: bool) -> bool {
    if !has_labels(toolbar) && !bare {
        return false;
    }
    let size = calc_size(toolbar, m, rows);
    let old = std::mem::replace(&mut toolbar.button_size, size);
    old != toolbar.button_size
}

fn has_arrow(toolbar: &Toolbar, button: &Button) -> bool {
    button.style & BTNS_DROPDOWN != 0 && toolbar.ex_style & TBSTYLE_EX_DRAWDDARROWS != 0
}

fn button_width(toolbar: &Toolbar, m: &Metrics, button: &Button) -> i32 {
    if button.style & BTNS_SEP != 0 {
        return if button.cx > 0 {
            button.cx
        } else if button.image > 0 {
            button.image
        } else {
            8
        };
    }
    if button.cx != 0 {
        return button.cx;
    }
    // A BTNS_AUTOSIZE button showing a label is as wide as it; under
    // the image (not TBSTYLE_LIST) the label keeps its edges whether
    // or not the button has an image. Windows Server 2022 and 2025,
    // comctl32 version 5 (#1008; bars985.c, run 50504366329): with the
    // standard images "First" (22 in Segoe UI 9) is 33 wide, 7, 2 x 2
    // and 22.
    let width = if button.style & BTNS_AUTOSIZE != 0 && shows_label(toolbar, button) {
        let valid_image = m.list && ((button.image >= 0 && (button.image as usize) < m.images) || button.image == I_IMAGECALLBACK);
        let image_room = (button.image != I_IMAGENONE).then_some(LIST_GAP);
        measure_button_with(m, string_size(toolbar, button, m), valid_image, m.images > 0, image_room).0
    } else {
        toolbar.button_size.0
    };
    width + if has_arrow(toolbar, button) { DROPDOWN_ARROW } else { 0 }
}

/// Button rectangles in client coordinates (hidden buttons are empty),
/// wrapping onto more rows when the toolbar is too narrow.
fn layout(toolbar: &Toolbar, m: &Metrics, width: i32, top: i32) -> Vec<Rect> {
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
            let w = button_width(toolbar, m, button);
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

/// The toolbar's metrics: its style, its default image list's image size
/// and count.
fn metrics(ctx: &ApiContext, hwnd: u32) -> Metrics {
    let list = style_of(ctx, hwnd) & TBSTYLE_LIST != 0;
    let (image_list, own_list, bitmap) = with_toolbar(ctx, hwnd, |t| (t.image_list, t.own_list, t.bitmap_size));
    let shared = ctx.shared.borrow();
    let lists = shared.ext.get::<ImageLists>();
    let (bitmap, images) = match lists.get(&image_list) {
        Some(l) if image_list != 0 => ((l.width, l.height), l.images.len()),
        _ => (bitmap, lists.get(&own_list).filter(|_| own_list != 0).map(|l| l.images.len()).unwrap_or(0)),
    };
    drop(shared);
    let font = LabelFont::of_window(ctx, hwnd).drawn();
    let pad = with_toolbar(ctx, hwnd, |t| t.padding);
    Metrics { list, bitmap, images, font, text_height: font.height(), pad }
}

/// Measure the buttons' labels again (after a label or the buttons
/// changed).
fn measure_labels(ctx: &ApiContext, hwnd: u32) {
    let font = LabelFont::of_window(ctx, hwnd).drawn();
    let texts: Vec<(Vec<u16>, bool)> = with_toolbar(ctx, hwnd, |t| t.buttons.iter().map(|b| (b.text.clone(), b.style & BTNS_NOPREFIX != 0)).collect());
    let widths: Vec<i32> = texts.iter().map(|(text, no_prefix)| if text.is_empty() { 0 } else { label_width(ctx, &font, text, *no_prefix) }).collect();
    with_toolbar(ctx, hwnd, |t| {
        for (button, width) in t.buttons.iter_mut().zip(widths) {
            button.label_width = width;
        }
    });
}

/// Size the buttons to their labels; a toolbar that may size itself
/// follows a new button height.
fn recalc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    recalc_with(ctx, memory, hwnd, false);
}

/// `recalc`, a TBSTYLE_LIST toolbar without labels measured too (`calc`).
fn remeasure(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    recalc_with(ctx, memory, hwnd, true);
}

fn recalc_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, bare: bool) {
    let m = metrics(ctx, hwnd);
    let rows = text_rows(ctx, &with_toolbar(ctx, hwnd, |t| t.clone()), &m);
    if with_toolbar(ctx, hwnd, |t| calc(t, &m, rows, bare)) {
        auto_size(ctx, memory, hwnd);
    }
    invalidate(ctx, hwnd);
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

/// How far down the client area the first row of buttons is: 2, a
/// flat toolbar's 0. Windows Server 2022 and 2025, comctl32 version 5
/// (#985; `scripts/windows-oracle/bars985.c`, run 50504366329, and
/// tabs917.c, run 50482346371; #1027, nc1018.c, run 50516485587): a
/// toolbar's buttons are at 2, a TBSTYLE_FLAT one's at 0; without
/// CCS_NODIVIDER the divider is non-client (`sync_divider`), above.
///
/// Version 6's are at 0 whatever the style (#1040; tb1040.c, run
/// 50547136013: TBSTYLE_FLAT or not, TBSTYLE_LIST, TBSTYLE_TRANSPARENT,
/// TBSTYLE_WRAPABLE, with labels or not).
fn toolbar_top(ctx: &ApiContext, hwnd: u32) -> i32 {
    if ctx.shared.borrow().uxtheme.themed {
        return 0;
    }
    top_margin(style_of(ctx, hwnd))
}

fn top_margin(style: u32) -> i32 {
    if style & TBSTYLE_FLAT != 0 { 0 } else { 2 }
}

/// The divider a toolbar without CCS_NODIVIDER has: its WM_NCCALCSIZE
/// takes 2 from the client area's top inside the frame, where it draws
/// a line in COLOR_3DSHADOW over one in COLOR_3DHILIGHT (#1027; Windows
/// Server 2022 and 2025, comctl32 versions 5 and 6, nc1018.c, run
/// 50516485587: a toolbar 40 high has a client area of 38 starting 2
/// down, a WS_BORDER one's 3 down).
fn sync_divider(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(window) = shared.gui.window_mut(hwnd) else { return };
    let top = if window.style & CCS_NODIVIDER == 0 { 2 } else { 0 };
    if window.nc_extra_top != top {
        window.nc_extra_top = top;
        window.nc_dirty = true;
    }
}

/// The font a toolbar, a status bar and a rebar have before WM_SETFONT
/// (WM_GETFONT answers it): the icon title and status font, Segoe UI 9
/// (12 pixels, lines 15 high; OTW's stand-in, Selawik, has lines of 16,
/// as on Windows). Windows Server 2022 and 2025, comctl32
/// version 5 (#985; bars985.c, run 50504366329): all three answer
/// WM_GETFONT with "Segoe UI" -12, and size themselves by it: a
/// TBSTYLE_LIST button "First" 33 x 21 (its label 22 and 11), a status
/// bar 22 high.
pub(crate) fn give_bar_font(ctx: &ApiContext, hwnd: u32) -> u32 {
    let font = crate::win32::controls::command_link_fonts(ctx).1;
    let mut shared = ctx.shared.borrow_mut();
    match shared.gui.window_mut(hwnd) {
        Some(w) if w.font == 0 => {
            w.font = font;
            font
        }
        Some(w) => w.font,
        None => 0,
    }
}

fn rects(ctx: &ApiContext, hwnd: u32) -> Vec<Rect> {
    let width = client(ctx, hwnd).0;
    let top = toolbar_top(ctx, hwnd);
    let m = metrics(ctx, hwnd);
    with_toolbar(ctx, hwnd, |toolbar| layout(toolbar, &m, width, top))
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
        let m = metrics(ctx, hwnd);
        with_toolbar(ctx, hwnd, |toolbar| layout(toolbar, &m, width, top))
    };
    // The rows and 4, flat or not, and the frame and divider round them
    // (#1027: Windows' client areas are 26 and 42 for buttons 22 and 38
    // high, with or without TBSTYLE_FLAT, nc1018.c, run 50516485587).
    let button_height = with_toolbar(ctx, hwnd, |t| t.button_size.1);
    let top = toolbar_top(ctx, hwnd);
    let bottom = rects.iter().map(|r| r.bottom).max().unwrap_or(top + button_height);
    let (_, t, _, b) = ctx.shared.borrow().gui.window(hwnd).map(user::nc_insets).unwrap_or_default();
    let height = bottom - top + 4 + t + b;
    user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, width, height, 0x4 | 0x10);
    invalidate(ctx, hwnd);
}

fn index_of(ctx: &ApiContext, hwnd: u32, command: u32) -> Option<usize> {
    with_toolbar(ctx, hwnd, |toolbar| toolbar.buttons.iter().position(|b| b.command == command))
}

/// Where a button's label goes (Wine's rcText): the button less its
/// drop-down arrow and edges; in a TBSTYLE_LIST toolbar right of the
/// image, else below it. A pressed or checked button's moves down and
/// right with it.
fn text_rect(toolbar: &Toolbar, m: &Metrics, button: &Button, rect: Rect) -> Rect {
    let mut r = rect;
    if has_arrow(toolbar, button) {
        r.right = (r.right - DROPDOWN_ARROW).max(r.left);
    }
    r = Rect::new(r.left + EDGE, r.top, r.right - EDGE, r.bottom);
    if m.list && button.image == I_IMAGENONE {
        r.left += m.pad.0 / 2;
    } else if m.list {
        r.left += m.bitmap.0 + LIST_GAP + 2;
    } else if m.images > 0 {
        r.top += m.pad.1 / 2 + m.bitmap.1 + 1;
    } else {
        r.top += m.pad.1 / 2 + 2;
    }
    if button.state & (TBSTATE_PRESSED | TBSTATE_CHECKED) != 0 {
        r = r.offset(1, 1);
    }
    r
}

/// A label of `width` in its text rectangle: a list toolbar's left and
/// centred on the line (DT_LEFT | DT_VCENTER | DT_SINGLELINE), else
/// centred along the top (DT_CENTER).
fn text_origin(m: &Metrics, r: Rect, width: i32) -> (i32, i32) {
    if m.list {
        (r.left, r.top + (r.height() - m.text_height) / 2)
    } else {
        (r.left + (r.width() - width) / 2, r.top)
    }
}

/// Where a button's image goes: centred in a toolbar without text, as
/// before; with labels where Windows puts it (Wine's rcBitmap): at the
/// padding's half from the top, centred across or, in a list toolbar,
/// at the left.
fn image_origin(toolbar: &Toolbar, m: &Metrics, button: &Button, rect: Rect, image: (i32, i32)) -> (i32, i32) {
    let arrow = if has_arrow(toolbar, button) { DROPDOWN_ARROW } else { 0 };
    let shift = i32::from(button.state & (TBSTATE_PRESSED | TBSTATE_CHECKED) != 0);
    if !has_labels(toolbar) {
        return (rect.left + (rect.width() - arrow - image.0) / 2 + shift, rect.top + (rect.height() - image.1) / 2 + shift);
    }
    let x = if m.list {
        rect.left + EDGE + if shows_label(toolbar, button) { m.pad.0 / 2 } else { LIST_GAP / 2 }
    } else {
        rect.left + (rect.width() - arrow - m.bitmap.0) / 2
    };
    (x + shift, rect.top + m.pad.1 / 2 + shift)
}

/// A line of a label laid out to draw: its text, its bitmap-face layout
/// (None in a TrueType font) and its origin.
struct LabelLine {
    units: Vec<u16>,
    line: Option<crate::win32::ttfont::FaceLine>,
    at: (i32, i32),
}

/// A button's label laid out to draw: its lines, clip and state.
struct Label {
    lines: Vec<LabelLine>,
    clip: Rect,
    /// TBSTATE_ENABLED off: embossed, white under grey.
    disabled: bool,
    /// TBSTATE_INDETERMINATE: grey.
    indeterminate: bool,
    /// Its colour when enabled (button text, or the parent's clrText,
    /// clrTextHighlight for a hot button with TBCDRF_HILITEHOTTRACK).
    colour: Rgb,
    /// The white of a disabled one's embossing (clrBtnHighlight), and
    /// whether it is embossed at all (not with TBCDRF_NOETCHEDEFFECT).
    highlight: Rgb,
    etched: bool,
}

/// A label cut to `room` pixels with "..." after what fits
/// (DT_END_ELLIPSIS); whole when it fits.
fn fit_label(ctx: &ApiContext, font: &LabelFont, text: &[u16], room: i32) -> Vec<u16> {
    let width = |units: &[u16]| font.width(ctx, units);
    if width(text) <= room {
        return text.to_vec();
    }
    let dots: Vec<u16> = "...".encode_utf16().collect();
    // Whole characters only: a surrogate pair stays together.
    let mut cut = text.len();
    while cut > 0 {
        cut -= 1;
        if cut > 0 && (0xDC00..0xE000).contains(&text[cut]) {
            continue;
        }
        let candidate: Vec<u16> = text[..cut].iter().chain(&dots).copied().collect();
        if width(&candidate) <= room {
            return candidate;
        }
    }
    dots
}

/// A label on up to `rows` lines of `room` pixels (DrawText's
/// DT_WORDBREAK | DT_END_ELLIPSIS, #750): words go onto a line while they
/// fit, a word wider than the line has one of its own (cut where the
/// button ends), and what is left past the last line is cut with "...".
/// One row: the label on one line, cut with "...".
fn wrap_label(ctx: &ApiContext, font: &LabelFont, text: &[u16], room: i32, rows: i32) -> Vec<Vec<u16>> {
    if rows <= 1 {
        return vec![fit_label(ctx, font, text, room)];
    }
    let space = u16::from(b' ');
    let words: Vec<&[u16]> = text.split(|&u| u == space).filter(|w| !w.is_empty()).collect();
    let mut lines: Vec<Vec<u16>> = Vec::new();
    let mut current: Vec<u16> = Vec::new();
    let mut taken = 0;
    for word in &words {
        let candidate: Vec<u16> = if current.is_empty() { word.to_vec() } else { current.iter().copied().chain([space]).chain(word.iter().copied()).collect() };
        if current.is_empty() || font.width(ctx, &candidate) <= room {
            current = candidate;
        } else {
            lines.push(std::mem::take(&mut current));
            current = word.to_vec();
        }
        taken += 1;
        if lines.len() as i32 == rows - 1 {
            // The last line: the rest, cut with "..." when too long.
            let rest: Vec<&[u16]> = core::iter::once(current.as_slice()).chain(words[taken..].iter().copied()).collect();
            let rest: Vec<u16> = rest.join(&space);
            lines.push(fit_label(ctx, font, &rest, room));
            return lines;
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

/// A button's label laid out in its rectangle (None: it shows none): on
/// up to TB_SETMAXTEXTROWS lines under the image (one beside it), in the
/// toolbar's font.
fn label_for(ctx: &ApiContext, toolbar: &Toolbar, m: &Metrics, button: &Button, rect: Rect) -> Option<Label> {
    if rect.is_empty() || button.style & BTNS_SEP != 0 || !shows_label(toolbar, button) {
        return None;
    }
    let rows = if m.list { 1 } else { toolbar.max_text_rows };
    let r = text_rect(toolbar, m, button, rect);
    let shown = shown_label(&button.text, button.style & BTNS_NOPREFIX != 0);
    let lines = wrap_label(ctx, &m.font, &shown, r.width(), rows)
        .into_iter()
        .enumerate()
        .map(|(n, units)| {
            let (x, y) = text_origin(m, r, m.font.width(ctx, &units));
            LabelLine { line: m.font.line(ctx, &units), units, at: (x, y + n as i32 * m.text_height) }
        })
        .collect();
    Some(Label {
        lines,
        clip: r,
        disabled: button.state & TBSTATE_ENABLED == 0,
        indeterminate: button.state & TBSTATE_INDETERMINATE != 0,
        colour: sys_color(18),
        highlight: sys_color(20),
        etched: true,
    })
}

/// The labels the toolbar's buttons show, laid out.
#[cfg(test)]
fn labels(ctx: &ApiContext, toolbar: &Toolbar, m: &Metrics, rects: &[Rect]) -> Vec<Option<Label>> {
    toolbar.buttons.iter().zip(rects).map(|(button, rect)| label_for(ctx, toolbar, m, button, *rect)).collect()
}

/// The colour of a label's text (grey when disabled or indeterminate,
/// else its own: button text or the parent's from NM_CUSTOMDRAW) and,
/// when disabled and etched, of its embossed copy one pixel down and
/// right (clrBtnHighlight).
fn label_colours(label: &Label) -> (Rgb, Option<Rgb>) {
    let colour = if label.disabled || label.indeterminate { sys_color(16) } else { label.colour };
    (colour, (label.disabled && label.etched).then_some(label.highlight))
}

/// Draw the labels (Wine's TOOLBAR_DrawString) in a bitmap face: button
/// text, a disabled one embossed (white one pixel down and right, grey
/// over it), an indeterminate one grey; each cut at its text rectangle.
fn draw_labels(p: &mut user::Painter<'_>, labels: &[Option<Label>], font: &LabelFont) {
    let LabelFont::Face(face) = font else { return };
    for label in labels.iter().flatten() {
        let saved = p.clip.clone();
        let (colour, emboss) = label_colours(label);
        for text in &label.lines {
            let Some(line) = &text.line else { continue };
            let (x, y) = text.at;
            if let Some(white) = emboss {
                // The white copy cut at the rectangle moved with it.
                p.clip = saved.intersect_rect(&p.device(label.clip.offset(1, 1)));
                p.line_in(face, x + 1, y + 1, line, white);
            }
            p.clip = saved.intersect_rect(&p.device(label.clip));
            p.line_in(face, x, y, line, colour);
            p.clip = saved.clone();
        }
    }
}

/// Draw the labels in a TrueType font on the paint DC, as
/// `draw_labels` draws them in a bitmap face.
fn draw_labels_on_dc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, labels: &[Option<Label>], font: &LabelFont) {
    if !matches!(font, LabelFont::TrueType { .. }) {
        return;
    }
    for label in labels.iter().flatten() {
        let (colour, emboss) = label_colours(label);
        for text in &label.lines {
            let (x, y) = text.at;
            if let Some(white) = emboss {
                font.draw_on_dc(ctx, memory, hdc, x + 1, y + 1, &text.units, white, label.clip.offset(1, 1));
            }
            font.draw_on_dc(ctx, memory, hdc, x, y, &text.units, colour, label.clip);
        }
    }
}

/// What a toolbar draws a button with: the colours the parent may change
/// at CDDS_ITEMPREPAINT (as COLORREFs) and the text rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ItemColours {
    text: u32,
    mark: u32,
    text_highlight: u32,
    face: u32,
    highlight: u32,
    hot_track: u32,
}

impl Default for ItemColours {
    /// Wine's TOOLBAR_DrawButton: button text, highlight, highlight text,
    /// face and highlight; no hot-track colour.
    fn default() -> Self {
        let colorref = |index| crate::win32::gfx::rgb_to_colorref(sys_color(index));
        Self { text: colorref(18), mark: colorref(13), text_highlight: colorref(14), face: colorref(15), highlight: colorref(20), hot_track: 0 }
    }
}

/// A toolbar's NM_CUSTOMDRAW (#751): one NMTBCUSTOMDRAW in the process's
/// layout, sent to the toolbar's notify window.
struct CustomDraw {
    block: u32,
    hwnd: u32,
    parent: u32,
    id: u32,
    hdc: u32,
}

impl CustomDraw {
    fn new(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) -> Option<Self> {
        let (parent, id) = notify_parent(ctx, hwnd);
        if parent == 0 {
            return None;
        }
        let block = user::scratch(ctx, NMTBCUSTOMDRAW.size(memory.ptr_size() == 8));
        (block != 0).then_some(Self { block, hwnd, parent, id, hdc })
    }

    /// Ask the parent at `stage` of `rect`: the whole toolbar's (all else
    /// zero, as Wine sends it), or a button's (`item`: its command, CDIS_*
    /// state, dwData, text rectangle and colours). Its answer, and the
    /// colours and text rectangle as it left them.
    fn ask(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, stage: u32, rect: Rect, item: Option<(u32, u32, u32, Rect, ItemColours)>) -> (u32, ItemColours, Rect) {
        use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NM_CUSTOMDRAW};
        let size = NMTBCUSTOMDRAW.size(memory.ptr_size() == 8);
        let _ = memory.write_bytes(self.block, &vec![0u8; size as usize]);
        let view = crate::win32::x64::View::new(memory, &NMTBCUSTOMDRAW, self.block);
        for (field, value) in [(0, self.hwnd), (1, self.id), (2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, self.hdc)] {
            view.set(memory, field, value);
        }
        let _ = gdi::write_rect(memory, view.at(NMCD_RECT), rect);
        let (text_rect, colours) = match item {
            Some((command, state, data, text_rect, c)) => {
                for (field, value) in [
                    (NMCD_ITEM, command),
                    (NMCD_STATE, state),
                    (NMCD_LPARAM, data),
                    (TBCD_TEXT, c.text),
                    (TBCD_MARK, c.mark),
                    (TBCD_TEXT_HIGHLIGHT, c.text_highlight),
                    (TBCD_BTNFACE, c.face),
                    (TBCD_BTNHIGHLIGHT, c.highlight),
                    (TBCD_HOTTRACK, c.hot_track),
                    // TRANSPARENT, OPAQUE.
                    (TBCD_STRINGBKMODE, 1),
                    (TBCD_HLSTRINGBKMODE, 2),
                ] {
                    view.set(memory, field, value);
                }
                let _ = gdi::write_rect(memory, view.at(TBCD_RCTEXT), text_rect);
                (text_rect, c)
            }
            None => (Rect::new(0, 0, 0, 0), ItemColours::default()),
        };
        let answer = user::send(ctx, memory, self.parent, WM_NOTIFY, self.id, self.block);
        if item.is_none() {
            return (answer, colours, text_rect);
        }
        let colours = ItemColours {
            text: view.get32(memory, TBCD_TEXT),
            mark: view.get32(memory, TBCD_MARK),
            text_highlight: view.get32(memory, TBCD_TEXT_HIGHLIGHT),
            face: view.get32(memory, TBCD_BTNFACE),
            highlight: view.get32(memory, TBCD_BTNHIGHLIGHT),
            hot_track: view.get32(memory, TBCD_HOTTRACK),
        };
        let text_rect = gdi::read_rect(memory, view.at(TBCD_RCTEXT)).unwrap_or(text_rect);
        (answer, colours, text_rect)
    }

    fn end(self, ctx: &ApiContext) {
        user::free_scratch(ctx, self.block);
    }
}

/// A button's NMCUSTOMDRAW uItemState (Wine's TOOLBAR_TranslateState).
fn item_state(button: &Button, hot: bool) -> u32 {
    let mut state = 0;
    if button.state & TBSTATE_CHECKED != 0 {
        state |= CDIS_CHECKED;
    }
    if button.state & TBSTATE_PRESSED != 0 {
        state |= CDIS_SELECTED;
    }
    if button.state & TBSTATE_ENABLED == 0 {
        state |= CDIS_DISABLED;
    }
    if button.state & TBSTATE_INDETERMINATE != 0 {
        state |= CDIS_INDETERMINATE;
    }
    if button.state & TBSTATE_MARKED != 0 {
        state |= CDIS_MARKED;
    }
    if hot {
        state |= CDIS_HOT;
    }
    state
}

/// The theme's TP_BUTTON state for a button's CDIS_* state (Wine's
/// TOOLBAR_DrawButton): disabled, pressed, checked (hot or not), hot,
/// normal.
fn theme_state(state: u32) -> i32 {
    if state & CDIS_DISABLED != 0 {
        4
    } else if state & CDIS_SELECTED != 0 {
        3
    } else if state & CDIS_CHECKED != 0 {
        if state & CDIS_HOT != 0 { 6 } else { 5 }
    } else if state & CDIS_HOT != 0 {
        2
    } else {
        1
    }
}

/// Whether the toolbar tracks a hot button: a flat one (TBSTYLE_FLAT) or
/// any in a themed program (Wine: `GetWindowTheme`).
fn tracks_hot(ctx: &ApiContext, hwnd: u32) -> bool {
    style_of(ctx, hwnd) & TBSTYLE_FLAT != 0 || ctx.shared.borrow().uxtheme.themed
}

/// Draw a button's face and frame (Wine's TOOLBAR_DrawButton and
/// TOOLBAR_DrawFrame): the checked pattern (the face colour) when not
/// hot; TBCDRF_HILITEHOTTRACK's hot colour; then, themed, the theme's
/// button in its state, else a sunken edge when pressed or checked and a
/// raised one (BDR_RAISEDINNER) when hot in a flat toolbar; the
/// drop-down arrow.
#[allow(clippy::too_many_arguments)]
fn draw_face(p: &mut user::Painter<'_>, toolbar: &Toolbar, button: &Button, rect: Rect, state: u32, flags: u32, colours: &ItemColours, look: (bool, bool)) {
    let (flat, themed) = look;
    let hot = state & CDIS_HOT != 0;
    if state & (CDIS_CHECKED | CDIS_INDETERMINATE) != 0 && !hot && !themed {
        // The face colour the parent gave, else the light pattern.
        let face = crate::win32::gfx::colorref_to_rgb(colours.face);
        p.fill(rect.inflate(-1, -1), if colours.face == ItemColours::default().face { 0xE0E0E0 } else { face });
    }
    if hot && flags & TBCDRF_HILITEHOTTRACK != 0 {
        p.fill(rect, crate::win32::gfx::colorref_to_rgb(colours.hot_track));
    }
    if themed {
        if flags & TBCDRF_NOBACKGROUND == 0 {
            use crate::win32::uxtheme::look;
            let part = if has_arrow(toolbar, button) { 3 } else { 1 };
            if let Some(found) = look::look(look::Class::Toolbar, part, theme_state(state)) {
                crate::win32::uxtheme::draw::draw(p, &found, rect);
            }
        }
    } else if flags & TBCDRF_NOEDGES == 0 {
        if state & (CDIS_SELECTED | CDIS_CHECKED) != 0 {
            p.edge(rect, sys_color(16), sys_color(16), sys_color(20), sys_color(20));
        } else if hot && flat {
            let (white, shadow) = (crate::win32::gfx::colorref_to_rgb(colours.highlight), sys_color(16));
            p.hline(rect.left, rect.right - 1, rect.top, white);
            p.vline(rect.left, rect.top, rect.bottom - 1, white);
            p.hline(rect.left, rect.right, rect.bottom - 1, shadow);
            p.vline(rect.right - 1, rect.top, rect.bottom, shadow);
        }
    }
    if has_arrow(toolbar, button) {
        let ax = rect.right - DROPDOWN_ARROW + 3;
        let ay = rect.top + rect.height() / 2 - 1;
        for i in 0..3 {
            p.hline(ax + i, ax + 5 - i, ay + i, if button.state & TBSTATE_ENABLED != 0 { 0 } else { sys_color(16) });
        }
    }
}

/// Paint the toolbar (Wine's TOOLBAR_Refresh): the background and
/// divider, then the parent custom-draws (NM_CUSTOMDRAW, #751): the
/// whole first (CDDS_PREPAINT; CDRF_SKIPDEFAULT draws no buttons); with
/// CDRF_NOTIFYITEMDRAW each button but separators (CDDS_ITEMPREPAINT,
/// NMTBCUSTOMDRAW: its command, state, dwData, colours and text
/// rectangle), drawn in the colours it leaves and as its TBCDRF_* answer
/// says, or not at all (CDRF_SKIPDEFAULT); CDDS_ITEMPOSTPAINT and
/// CDDS_POSTPAINT when asked for. The hot button (#751) is raised in a
/// flat toolbar, in the theme's hot state when themed, and shows its
/// image from the hot list.
fn paint_toolbar(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT};
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let toolbar = with_toolbar(ctx, hwnd, |t| t.clone());
    let rects = rects(ctx, hwnd);
    let m = metrics(ctx, hwnd);
    let (width, height) = client(ctx, hwnd);
    let divider = style_of(ctx, hwnd) & CCS_NODIVIDER == 0;
    let flat = style_of(ctx, hwnd) & TBSTYLE_FLAT != 0;
    let themed = ctx.shared.borrow().uxtheme.themed;
    let draw = CustomDraw::new(ctx, memory, hwnd, hdc);
    let client = Rect::new(0, 0, width, height);
    erase_background(ctx, memory, hwnd, hdc, draw.as_ref());
    if divider {
        // Above the client area (#1027).
        let mut shared = ctx.shared.borrow_mut();
        let frame = shared.gui.window(hwnd).map(|w| (w.width, user::nc_insets(w))).filter(|(_, insets)| insets.1 >= 2);
        if let Some((window_width, (l, t, r, _))) = frame {
            user::with_painter(&mut shared, hwnd, false, |p| {
                p.hline(l, window_width - r, t - 2, sys_color(16));
                p.hline(l, window_width - r, t - 1, sys_color(20));
            });
        }
    }
    let base = draw.as_ref().map_or(0, |d| d.ask(ctx, memory, CDDS_PREPAINT, client, None).0);
    if base & CDRF_SKIPDEFAULT == 0 {
        for (index, (button, rect)) in toolbar.buttons.iter().zip(&rects).enumerate() {
            let rect = *rect;
            if rect.is_empty() {
                continue;
            }
            if button.style & BTNS_SEP != 0 {
                // Separators are not custom-drawn.
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| {
                    let x = rect.left + rect.width() / 2 - 1;
                    p.vline(x, rect.top + 1, rect.bottom - 1, sys_color(16));
                    p.vline(x + 1, rect.top + 1, rect.bottom - 1, sys_color(20));
                });
                continue;
            }
            let hot = toolbar.hot == Some(index) && (flat || themed);
            let state = item_state(button, hot);
            let mut colours = ItemColours::default();
            let mut flags = 0;
            let mut item_answer = 0;
            let mut text_rect = text_rect(&toolbar, &m, button, rect);
            if let Some(draw) = draw.as_ref().filter(|_| base & CDRF_NOTIFYITEMDRAW != 0) {
                let (answer, given, given_rect) = draw.ask(ctx, memory, CDDS_ITEMPREPAINT, rect, Some((button.command, state, button.data, text_rect, colours)));
                item_answer = answer & 0xFFFF;
                flags = answer & 0xFFFF_0000;
                colours = given;
                // Only its right and bottom may change (Wine).
                text_rect = Rect::new(text_rect.left, text_rect.top, given_rect.right, given_rect.bottom);
            }
            if item_answer & CDRF_SKIPDEFAULT != 0 {
                continue;
            }
            // TBCDRF_NOOFFSET: a pressed or checked button's label and
            // image stay where they are.
            let placed = if flags & TBCDRF_NOOFFSET != 0 { Button { state: button.state & !(TBSTATE_PRESSED | TBSTATE_CHECKED), ..button.clone() } } else { button.clone() };
            // Themed, the label keeps the theme's colours unless the
            // parent says TBCDRF_USECDCOLORS (#769).
            let text_colours = if themed && flags & TBCDRF_USECDCOLORS == 0 {
                let default = ItemColours::default();
                ItemColours { text: default.text, text_highlight: default.text_highlight, ..colours }
            } else {
                colours
            };
            // A marked button (TB_MARKBUTTON, #769) but with
            // TBCDRF_NOMARK: its label in clrTextHighlight on clrMark,
            // its image blended with the highlight.
            let marked = state & CDIS_MARKED != 0 && flags & TBCDRF_NOMARK == 0;
            let mut backs = Vec::new();
            let label = label_for(ctx, &toolbar, &m, &placed, rect).map(|mut label| {
                label.clip = Rect::new(label.clip.left, label.clip.top, label.clip.right.min(text_rect.right), label.clip.bottom.min(text_rect.bottom));
                let (colour, back) = label_look(state, flags, &text_colours, &colours);
                label.colour = crate::win32::gfx::colorref_to_rgb(colour);
                if let Some(back) = back {
                    // nHLStringBkMode OPAQUE: each line's cell filled.
                    for line in &label.lines {
                        let cell = Rect::new(line.at.0, line.at.1, line.at.0 + m.font.width(ctx, &line.units), line.at.1 + m.text_height);
                        backs.push((cell.intersect(&label.clip), crate::win32::gfx::colorref_to_rgb(back)));
                    }
                }
                label.highlight = crate::win32::gfx::colorref_to_rgb(colours.highlight);
                label.etched = flags & TBCDRF_NOETCHEDEFFECT == 0;
                label
            });
            let label = [label];
            {
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| {
                    draw_face(p, &toolbar, button, rect, state, flags, &colours, (flat, themed));
                    for (cell, colour) in &backs {
                        p.fill(*cell, *colour);
                    }
                    draw_labels(p, &label, &m.font);
                });
            }
            // A TrueType font's label on the DC (#750), in the same colours.
            draw_labels_on_dc(ctx, memory, hdc, &label, &m.font);
            // The image through the DC: the disabled list's for a
            // disabled button, the hot list's for the hot one.
            if button.image >= 0 {
                let enabled = button.state & TBSTATE_ENABLED != 0;
                let list = if !enabled && toolbar.disabled_list != 0 {
                    toolbar.disabled_list
                } else if hot && toolbar.hot_list != 0 {
                    toolbar.hot_list
                } else if toolbar.image_list != 0 {
                    toolbar.image_list
                } else {
                    toolbar.own_list
                };
                let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).and_then(|l| l.images.get(button.image as usize).cloned());
                if let Some(image) = image {
                    let (x, y) = image_origin(&toolbar, &m, &placed, rect, (image.width, image.height));
                    let greyed = !enabled && list != toolbar.disabled_list;
                    if marked && !greyed {
                        // ILD_BLEND50: half the highlight colour.
                        draw_blended(ctx, memory, hdc, x, y, &image, Some(crate::win32::gfx::colorref_to_rgb(ItemColours::default().mark)));
                    } else if flags & TBCDRF_BLENDICON != 0 && !greyed {
                        draw_blended(ctx, memory, hdc, x, y, &image, None);
                    } else {
                        draw_image(ctx, memory, hdc, x, y, &image, None, greyed);
                    }
                }
            }
            if let Some(draw) = draw.as_ref().filter(|_| item_answer & CDRF_NOTIFYPOSTPAINT != 0) {
                draw.ask(ctx, memory, CDDS_ITEMPOSTPAINT, rect, Some((button.command, state, button.data, text_rect, colours)));
            }
        }
        if let Some(draw) = draw.as_ref().filter(|_| base & CDRF_NOTIFYPOSTPAINT != 0) {
            draw.ask(ctx, memory, CDDS_POSTPAINT, client, None);
        }
    }
    if let Some(draw) = draw {
        draw.end(ctx);
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// A label's text colour and the colour behind it (None: none), as
/// Wine's TOOLBAR_DrawString: the hot one's clrTextHighlight with
/// TBCDRF_HILITEHOTTRACK; a disabled or indeterminate one's grey (see
/// `label_colours`); a marked one's clrTextHighlight on clrMark (but
/// with TBCDRF_NOMARK); else clrText. COLORREFs; `text` are the text
/// colours to use (the theme's unless TBCDRF_USECDCOLORS), `given` the
/// parent's.
fn label_look(state: u32, flags: u32, text: &ItemColours, given: &ItemColours) -> (u32, Option<u32>) {
    if state & CDIS_HOT != 0 && flags & TBCDRF_HILITEHOTTRACK != 0 {
        (text.text_highlight, None)
    } else if state & (CDIS_DISABLED | CDIS_INDETERMINATE) != 0 {
        (text.text, None)
    } else if state & CDIS_MARKED != 0 && flags & TBCDRF_NOMARK == 0 {
        (text.text_highlight, Some(given.mark))
    } else {
        (text.text, None)
    }
}

/// Draw `image` half blended (#769): with `colour` (ImageList_Draw's
/// ILD_BLEND50, a marked button's image) or, None, with what is under it
/// (TBCDRF_BLENDICON); its see-through pixels left alone.
fn draw_blended(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, image: &IconImage, colour: Option<Rgb>) {
    let half = |a: Rgb, b: Rgb| (((a >> 16 & 0xFF) + (b >> 16 & 0xFF)) / 2) << 16 | (((a >> 8 & 0xFF) + (b >> 8 & 0xFF)) / 2) << 8 | ((a & 0xFF) + (b & 0xFF)) / 2;
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        for dy in 0..image.height {
            for dx in 0..image.width {
                let Some(Some(pixel)) = image.pixels.get((dy * image.width + dx) as usize) else { continue };
                let (px, py) = dctx.pt(x + dx, y + dy);
                let Some(under) = colour.or_else(|| target.surface.get(px, py)) else { continue };
                target.plot(px, py, half(*pixel & 0xFF_FFFF, under & 0xFF_FFFF), crate::win32::gfx::R2_COPYPEN);
            }
        }
    });
}

/// The style a toolbar is created with, as Windows' (Wine's
/// TOOLBAR_NCCreate, #780): one with neither CCS_TOP nor CCS_NOMOVEY gets
/// CCS_TOP, and TBSTYLE_TRANSPARENT too when it is TBSTYLE_FLAT, so a
/// flat toolbar shows its parent's background round its buttons. Only at
/// creation: a style set later is kept as given.
fn created_style(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(window) = shared.gui.window_mut(hwnd) else { return };
    if window.style & (CCS_TOP | CCS_NOMOVEY) == 0 {
        window.style |= CCS_TOP;
        if window.style & TBSTYLE_FLAT != 0 {
            window.style |= TBSTYLE_TRANSPARENT;
        }
    }
}

/// Whether the toolbar draws its parent's background under its buttons:
/// a TBSTYLE_TRANSPARENT one, or any themed one (Wine:
/// TOOLBAR_IsThemed in TOOLBAR_DoEraseBackground, #780).
fn shows_parent(ctx: &ApiContext, hwnd: u32) -> bool {
    style_of(ctx, hwnd) & TBSTYLE_TRANSPARENT != 0 || ctx.shared.borrow().uxtheme.window_themed(hwnd)
}

/// The toolbar's background (Wine's TOOLBAR_DoEraseBackground, done in
/// WM_PAINT as comctl32 v6 does, #769): with TBSTYLE_CUSTOMERASE the
/// parent is asked first (CDDS_PREERASE; CDRF_SKIPDEFAULT: it erased);
/// the face colour; then a TBSTYLE_TRANSPARENT toolbar's parent draws
/// its own background under it (`parent_background`); CDDS_POSTERASE
/// when the parent asked for it (CDRF_NOTIFYPOSTERASE).
fn erase_background(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, draw: Option<&CustomDraw>) {
    use crate::win32::header::CDRF_SKIPDEFAULT;
    let style = style_of(ctx, hwnd);
    let zero = Rect::new(0, 0, 0, 0);
    let answer = match draw {
        Some(draw) if style & TBSTYLE_CUSTOMERASE != 0 => draw.ask(ctx, memory, CDDS_PREERASE, zero, None).0 & 0xFFFF,
        _ => 0,
    };
    if answer & CDRF_SKIPDEFAULT != 0 {
        return;
    }
    let (width, height) = client(ctx, hwnd);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| p.fill(Rect::new(0, 0, width, height), sys_color(15)));
    }
    if shows_parent(ctx, hwnd) {
        parent_background(ctx, memory, hwnd, hdc);
    }
    if let (Some(draw), true) = (draw, answer & CDRF_NOTIFYPOSTERASE != 0) {
        draw.ask(ctx, memory, CDDS_POSTERASE, zero, None);
    }
}

/// A transparent toolbar's parent draws its background on the toolbar's
/// DC, its origin moved so the parent's client coordinates land under
/// the toolbar (Wine: OffsetWindowOrgEx, then WM_ERASEBKGND). In a
/// themed program as DrawThemeParentBackground does: WM_PRINTCLIENT
/// after it (a WinForms panel paints its colour only then; a built-in
/// parent, a rebar, paints itself without its children, #780).
fn parent_background(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    const WM_PRINTCLIENT: u32 = 0x0318;
    const PRF_CLIENT: u32 = 0x4;
    let (parent, offset) = {
        let shared = ctx.shared.borrow();
        let Some(parent) = shared.gui.window(hwnd).map(|w| w.parent).filter(|&p| p != 0) else { return };
        let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
        let (px, py) = user::client_screen_origin(&shared.gui, parent);
        (parent, (cx - px, cy - py))
    };
    let saved = ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| dc.attrs.window_org);
    let Some(saved) = saved else { return };
    let set = |org: (i32, i32)| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.window_org = org;
        }
    };
    set((saved.0 + offset.0, saved.1 + offset.1));
    user::send(ctx, memory, parent, user::WM_ERASEBKGND, hdc, 0);
    if ctx.shared.borrow().uxtheme.themed {
        user::send(ctx, memory, parent, WM_PRINTCLIENT, hdc, PRF_CLIENT);
    }
    set(saved);
}

/// TB_HITTEST's answer for (`x`, `y`) with the buttons' rectangles
/// and whether each is a separator and hidden: the index of the button
/// the point is in (a disabled one too); for a separator, the negative
/// of one more than its index; off the buttons, the negative of two more
/// than the index of the last button of the row the point is beside (of
/// the last row, below them all: one more than the count); above the
/// first row, the count.
///
/// Windows Server 2022 and 2025, comctl32 version 5
/// (`scripts/windows-oracle/tabs917.c`, run 50482346371, kept as
/// `testdata/tabs917-windows.txt`): two buttons 23 wide, "-3:-3 0:0
/// 23:1 46:-3" along their row and "-3:-3" below it; a button, a
/// separator, two buttons "-3:-5 0:0 23:-2 31:2 54:3 77:-5"; two rows of
/// two "-3:-3 0:0 23:1 46:-3" and "-3:-5 0:2 23:3 46:-5"; no buttons
/// -1. A TBSTYLE_FLAT toolbar (`flat`) answers the count in the row of
/// pixels just under its first row of buttons too (#971: buttons
/// `0,0..23,22`, "-3:2" at y 22 and "-3:-3" at y 23; only one row of
/// flat buttons was measured).
fn hit_test(rects: &[Rect], kinds: &[(bool, bool)], flat: bool, x: i32, y: i32) -> i32 {
    let shown = |i: usize| !kinds[i].1 && !rects[i].is_empty();
    if let Some(i) = (0..rects.len()).find(|&i| shown(i) && rects[i].contains(x, y)) {
        return if kinds[i].0 { -(i as i32) - 1 } else { i as i32 };
    }
    let count = rects.len() as i32;
    let Some(first) = (0..rects.len()).find(|&i| shown(i)) else { return -count - 1 };
    if y < rects[first].top || (flat && y == rects[first].bottom) {
        return count;
    }
    // The rows: each starts with the first button shown at a new top.
    let mut top = rects[first].top;
    for i in (first + 1..rects.len()).filter(|&i| shown(i)) {
        if rects[i].top != top {
            // `i` starts a row: was the point beside the one before it?
            if y < rects[i].top {
                return -(i as i32) - 1;
            }
            top = rects[i].top;
        }
    }
    -count - 1
}

/// The button at (`x`, `y`) of the toolbar's client area that can be hot:
/// not a separator, not hidden (Wine's TOOLBAR_InternalHitTest).
fn button_at(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> Option<usize> {
    let rects = rects(ctx, hwnd);
    with_toolbar(ctx, hwnd, |t| {
        t.buttons.iter().zip(&rects).position(|(b, r)| !r.is_empty() && r.contains(x, y) && b.state & TBSTATE_HIDDEN == 0).filter(|&i| t.buttons[i].style & BTNS_SEP == 0)
    })
}

/// Make button `new` hot (None: none), as Wine's TOOLBAR_SetHotItemEx:
/// the parent is told first (TBN_HOTITEMCHANGE with NMTBHOTITEM: the old
/// and new commands, `reason` with HICF_ENTERING when none was hot,
/// HICF_LEAVING when none will be) and may refuse (a non-zero answer); a
/// disabled button is never hot. The two buttons are drawn again.
fn set_hot(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, new: Option<usize>, reason: u32) {
    let (old, old_id, new_id, enabled) = with_toolbar(ctx, hwnd, |t| {
        let command = |i: Option<usize>| i.and_then(|i| t.buttons.get(i)).map_or(0, |b| b.command);
        (t.hot, command(t.hot), command(new), new.and_then(|i| t.buttons.get(i)).is_some_and(|b| b.state & TBSTATE_ENABLED != 0))
    });
    if old == new {
        return;
    }
    let mut flags = reason;
    if old.is_none() {
        flags |= HICF_ENTERING;
    }
    if new.is_none() {
        flags |= HICF_LEAVING;
    }
    let (parent, id) = notify_parent(ctx, hwnd);
    let refused = parent != 0 && {
        let block = user::scratch(ctx, 48);
        let _ = memory.write_bytes(block, &[0u8; 48]);
        let view = crate::win32::x64::View::new(memory, &NMTBHOTITEM, block);
        for (field, value) in [(0, hwnd), (1, id), (2, TBN_HOTITEMCHANGE), (4, old_id), (5, new_id), (6, flags)] {
            view.set(memory, field, value);
        }
        let answer = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
        user::free_scratch(ctx, block);
        answer != 0
    };
    if refused {
        return;
    }
    with_toolbar(ctx, hwnd, |t| t.hot = new.filter(|_| enabled));
    invalidate(ctx, hwnd);
}

/// The pointer moved over the toolbar (Wine's TOOLBAR_MouseMove): the
/// button under it is hot in a flat or themed toolbar (with anchor
/// highlighting only another button, not none), and the toolbar watches
/// for the pointer leaving (TrackMouseEvent TME_LEAVE) to make none hot.
fn mouse_moved(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, lparam: u32) {
    let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
    if ctx.shared.borrow().gui.mouse_leave != hwnd {
        // TRACKMOUSEEVENT { cbSize, TME_LEAVE, hwndTrack, 0 }.
        let block = user::scratch(ctx, 32);
        let _ = memory.write_bytes(block, &[0u8; 32]);
        let size = if memory.ptr_size() == 8 { 24 } else { 16 };
        let _ = memory.write_u32(block, size);
        let _ = memory.write_u32(block + 4, 2);
        let _ = memory.write_u32(block + 8, hwnd);
        user::track_mouse_event(ctx, memory, block);
        user::free_scratch(ctx, block);
    }
    if !tracks_hot(ctx, hwnd) {
        return;
    }
    let hit = button_at(ctx, hwnd, x, y);
    if !with_toolbar(ctx, hwnd, |t| t.anchor) || hit.is_some() {
        set_hot(ctx, memory, hwnd, hit, HICF_MOUSE);
    }
}

fn add_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, count: u32, info: u32) -> u32 {
    // TBADDBITMAP: hInst, nID (both pointer-sized).
    let size = memory.ptr_size();
    let instance = memory.read_ptr(info).unwrap_or(0);
    let instance = if instance == u64::MAX { u32::MAX } else { instance as u32 };
    let id = memory.read_ptr(info + size).unwrap_or(0) as u32;
    // HINST_COMMCTRL's small standard images (IDB_STD_SMALL_COLOR,
    // IDB_VIEW_SMALL_COLOR, IDB_HIST_SMALL_COLOR) make the images 16 x 16
    // as TB_SETBITMAPSIZE does, whatever size it gave before: Windows
    // Server 2022 and 2025, comctl32 versions 5 and 6 (#1040; tb1040.c,
    // run 50547136013): after TB_SETBITMAPSIZE 20 x 10, 8 x 8 or 32 x 32
    // the buttons are 23 x 22, a TBSTYLE_LIST toolbar's 47, 35 and 59 x
    // 22, and the toolbar's image list is 16 x 16.
    if instance == u32::MAX && matches!(id, 0 | 4 | 8) && with_toolbar(ctx, hwnd, |t| t.image_list == 0 && t.own_list == 0) {
        set_bitmap_size(ctx, memory, hwnd, (16, 16));
    }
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

/// The images' size made `size` (TB_SETBITMAPSIZE, TB_SETIMAGELIST,
/// the standard images added): the buttons the images and the padding
/// across, smaller too, a TBSTYLE_LIST toolbar's the old images' width
/// and 4 more, labels or none; their height what the labels and the
/// images make it. The same size again changes nothing (#730: the button
/// size TB_SETBUTTONSIZE gave stays). Windows Server 2022 and 2025,
/// comctl32 version 5 (#1008, bars1008.c, run 50509578644; #1028,
/// nc1018.c, run 50516485587): 0 x 0 and 1 x 1 make buttons 8 x 7, 20 x
/// 10 27 x 16, from the 23 x 22 a toolbar starts with; a TBSTYLE_LIST
/// one's 16 x 15 after 16 43 x 21, 8 x 8 after 20 39 x 21 with labels.
/// Returns whether the size changed.
fn set_bitmap_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, size: (i32, i32)) -> bool {
    let m = metrics(ctx, hwnd);
    let m = Metrics { bitmap: size, ..m };
    let rows = text_rows(ctx, &with_toolbar(ctx, hwnd, |t| t.clone()), &m);
    let changed = with_toolbar(ctx, hwnd, |t| {
        let old = t.bitmap_size;
        if size == old {
            return false;
        }
        t.bitmap_size = size;
        let height = if has_labels(t) { calc_size(t, &m, rows).1 } else { size.1 + t.padding.1 };
        t.button_size = (size.0 + t.padding.0 + if m.list { old.0 + LIST_GAP } else { 0 }, height);
        true
    });
    if changed {
        auto_size(ctx, memory, hwnd);
        invalidate(ctx, hwnd);
    }
    changed
}

pub fn toolbar_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // Its tooltip (TBSTYLE_TOOLTIPS, #729).
    if let Some(answer) = crate::win32::tooltips::toolbar_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    let wide_text = matches!(msg, 0x444 | 0x443 | 0x43F | 0x440 | 0x44D | 0x44B);
    match msg {
        // WM_NCCREATE (#780).
        // A TBSTYLE_LIST toolbar's buttons start 4 wider, 27 x 22
        // (#1028; nc1018.c, run 50516485587: not when TB_SETSTYLE or
        // SetWindowLong gives it the style later).
        user::WM_NCCREATE => {
            created_style(ctx, hwnd);
            sync_divider(ctx, hwnd);
            if style_of(ctx, hwnd) & TBSTYLE_LIST != 0 {
                with_toolbar(ctx, hwnd, |t| t.button_size = (23 + LIST_GAP, 22));
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        0x0001 => {
            // WM_CREATE: the owner is the parent; the labels' font the
            // bars' own (#985).
            let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
            with_toolbar(ctx, hwnd, |t| t.parent = parent);
            give_bar_font(ctx, hwnd);
            measure_labels(ctx, hwnd);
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
        // WM_SETFONT (TOOLBAR_SetFont, #750): the labels are measured
        // again in the font (0: the default) and the buttons sized to
        // them; WM_GETFONT gives it back (DefWindowProc keeps it).
        user::WM_SETFONT => {
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            measure_labels(ctx, hwnd);
            remeasure(ctx, memory, hwnd);
            0
        }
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
        // WM_MOUSEMOVE: the button under the pointer is hot (#751).
        0x0200 => {
            mouse_moved(ctx, memory, hwnd, lparam);
            0
        }
        // WM_MOUSELEAVE: none is hot, unless anchored (Wine's
        // TOOLBAR_LeaveNotify).
        0x02A3 => {
            if with_toolbar(ctx, hwnd, |t| t.hot.is_some() && !t.anchor) {
                set_hot(ctx, memory, hwnd, None, HICF_MOUSE);
            }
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
                    (4, button.command),
                    (6, button.image as u32),
                    (7, button.command),
                    (8, button.state as u32),
                    (9, button.style as u32),
                    (10, button.data),
                ] {
                    view.set(memory, index, value);
                }
                let _ = gdi::write_rect(memory, view.at(14), r);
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
        // TB_ENABLEBUTTON, TB_CHECKBUTTON, TB_PRESSBUTTON, TB_HIDEBUTTON,
        // TB_INDETERMINATE, TB_MARKBUTTON (#769)
        0x401..=0x406 => {
            let Some(index) = index_of(ctx, hwnd, wparam) else { return 0 };
            let bit = [TBSTATE_ENABLED, TBSTATE_CHECKED, TBSTATE_PRESSED, TBSTATE_HIDDEN, TBSTATE_INDETERMINATE, TBSTATE_MARKED][(msg - 0x401) as usize];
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
            let was_hidden = with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.buttons[index].state, lparam as u8) & TBSTATE_HIDDEN);
            if was_hidden != lparam as u8 & TBSTATE_HIDDEN {
                recalc(ctx, memory, hwnd);
            }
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
                let count = new.len();
                for (offset, button) in new.into_iter().enumerate() {
                    t.buttons.insert(at + offset, button);
                }
                // The hot button stays the same button.
                t.hot = t.hot.map(|h| if h >= at { h + count } else { h });
            });
            // Labels size the buttons (TOOLBAR_InternalInsertButtonsT).
            measure_labels(ctx, hwnd);
            recalc(ctx, memory, hwnd);
            auto_size_if_needed(ctx, memory, hwnd);
            let _ = wide_text;
            1
        }
        // TB_DELETEBUTTON
        0x416 => {
            let removed = with_toolbar(ctx, hwnd, |t| {
                let index = wparam as usize;
                if index >= t.buttons.len() {
                    return false;
                }
                t.buttons.remove(index);
                t.hot = t.hot.and_then(|h| match h.cmp(&index) {
                    std::cmp::Ordering::Less => Some(h),
                    std::cmp::Ordering::Equal => None,
                    std::cmp::Ordering::Greater => Some(h - 1),
                });
                true
            });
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
            let added_any = !added.is_empty();
            let first = with_toolbar(ctx, hwnd, |t| {
                let first = t.strings.len() as u32;
                t.strings.extend(added);
                first
            });
            if added_any {
                remeasure(ctx, memory, hwnd);
            }
            first
        }
        // TB_HITTEST(0, POINT*)
        0x445 => {
            let (x, y) = (memory.read_u32(lparam).unwrap_or(0) as i32, memory.read_u32(lparam + 4).unwrap_or(0) as i32);
            let rects = rects(ctx, hwnd);
            let kinds: Vec<(bool, bool)> = with_toolbar(ctx, hwnd, |t| t.buttons.iter().map(|b| (b.style & BTNS_SEP != 0, b.state & TBSTATE_HIDDEN != 0)).collect());
            hit_test(&rects, &kinds, style_of(ctx, hwnd) & TBSTYLE_FLAT != 0, x, y) as u32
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
            if msg == 0x41F {
                // Never smaller than the images and their padding.
                // (TB_SETPADDING's padding, #1040: 5 x 5 after a padding
                // of 20 x 10 makes buttons 36 x 26.)
                with_toolbar(ctx, hwnd, |t| t.button_size = (size.0.max(t.bitmap_size.0 + t.padding.0), size.1.max(t.bitmap_size.1 + t.padding.1)));
                return 1;
            }
            // A side of 0 is 1, -1 keeps that side.
            let old = with_toolbar(ctx, hwnd, |t| t.bitmap_size);
            let size = (if size.0 == 0xFFFF { old.0 } else { size.0.max(1) }, if size.1 == 0xFFFF { old.1 } else { size.1.max(1) });
            set_bitmap_size(ctx, memory, hwnd, size);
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
        // TB_SETIMAGELIST / GET, hot and disabled lists. The images'
        // size becomes the list's, or 1 x 1 without one, as
        // TB_SETBITMAPSIZE makes it (`set_bitmap_size`). Windows Server
        // 2022 and 2025, comctl32 versions 5 and 6 (#1040;
        // `scripts/windows-oracle/tb1040.c`, run 50547136013): a toolbar
        // with a list of 24 x 24 has buttons 31 x 30, with labels or
        // not, a TBSTYLE_LIST one's 51 x 30 (the old 16, 4 and 7 more);
        // TB_SETIMAGELIST 0 makes them 8 x 7 (8 x 23 with a line of
        // labels), a TBSTYLE_LIST one's 36 x 7.
        0x430 => {
            let old = with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.image_list, lparam));
            let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&lparam).filter(|_| lparam != 0).map(|l| (l.width, l.height));
            if !set_bitmap_size(ctx, memory, hwnd, size.unwrap_or((1, 1))) {
                recalc(ctx, memory, hwnd);
            }
            old
        }
        // (The one TB_ADDBITMAP made when none was set: #1040, tb1040.c,
        // its image list 16 x 16 after the standard images.)
        0x431 => with_toolbar(ctx, hwnd, |t| if t.image_list != 0 { t.image_list } else { t.own_list }),
        0x434 => {
            let old = with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.hot_list, lparam));
            invalidate(ctx, hwnd);
            old
        }
        0x435 => with_toolbar(ctx, hwnd, |t| t.hot_list),
        0x436 => with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.disabled_list, lparam)),
        0x437 => with_toolbar(ctx, hwnd, |t| t.disabled_list),
        // TB_SETSTYLE, TB_GETSTYLE
        0x438 => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.style = (window.style & 0xFFFF_0000) | (lparam & 0xFFFF);
            }
            sync_divider(ctx, hwnd);
            invalidate(ctx, hwnd);
            0
        }
        // WM_STYLECHANGED: CCS_NODIVIDER given or taken (#1027).
        user::WM_STYLECHANGED => {
            sync_divider(ctx, hwnd);
            invalidate(ctx, hwnd);
            0
        }
        0x439 => style_of(ctx, hwnd) & 0xFFFF,
        // TB_GETBUTTONSIZE
        0x43A => with_toolbar(ctx, hwnd, |t| (t.button_size.0 as u32 & 0xFFFF) | ((t.button_size.1 as u32) << 16)),
        // TB_SETBUTTONWIDTH(MAKELPARAM(min, max)), TB_SETMAXTEXTROWS(rows):
        // the buttons measured again; TB_GETTEXTROWS.
        // (The same limits again measure nothing: #1028, nc1018.c, run
        // 50517496642.)
        0x43B | 0x43C => {
            let changed = with_toolbar(ctx, hwnd, |t| {
                if msg == 0x43B {
                    let limits = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
                    let changed = limits != (t.cx_min, t.cx_max);
                    (t.cx_min, t.cx_max) = limits;
                    changed
                } else {
                    t.max_text_rows = wparam as i32;
                    true
                }
            });
            if changed {
                remeasure(ctx, memory, hwnd);
            }
            1
        }
        0x43D => with_toolbar(ctx, hwnd, |t| t.max_text_rows as u32),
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
                    // A separator's own width; a button's as laid out.
                    let width = if button.style & BTNS_SEP != 0 { button.cx } else { rects(ctx, hwnd).get(index).map(|r| r.width()).unwrap_or(0) };
                    info.set(memory, 6, width as u32 & 0xFFFF);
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
                let cx = info.get32(memory, 6) as u16 as i32;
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
                    if mask & 0x40 != 0 {
                        button.cx = cx;
                    }
                    if let Some(text) = text {
                        button.text = text;
                    }
                });
                measure_labels(ctx, hwnd);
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
        // TB_GETHOTITEM: the hot button's index (-1 for none, and always
        // in a toolbar neither flat nor themed, as Wine has it).
        0x447 => match with_toolbar(ctx, hwnd, |t| t.hot) {
            Some(index) if tracks_hot(ctx, hwnd) => index as u32,
            _ => u32::MAX,
        },
        // TB_SETHOTITEM(index), TB_SETHOTITEM2(index, HICF_* flags): the
        // previous hot button's index (-1: none); an index past the
        // buttons changes nothing, a negative one makes none hot.
        0x448 | 0x45E => {
            let (old, count) = with_toolbar(ctx, hwnd, |t| (t.hot, t.buttons.len()));
            let index = wparam as i32;
            if index >= 0 && index as usize >= count {
                return old.map_or(u32::MAX, |i| i as u32);
            }
            let reason = if msg == 0x45E { lparam } else { HICF_OTHER };
            set_hot(ctx, memory, hwnd, usize::try_from(index).ok(), reason);
            old.map_or(u32::MAX, |i| i as u32)
        }
        // TB_SETANCHORHIGHLIGHT (the old setting), TB_GETANCHORHIGHLIGHT.
        0x449 => u32::from(with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.anchor, wparam != 0))),
        0x44A => u32::from(with_toolbar(ctx, hwnd, |t| t.anchor)),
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
        // (wParam a mask of the styles to change, 0 for all.)
        0x454 => {
            let old = with_toolbar(ctx, hwnd, |t| {
                let new = if wparam != 0 { (t.ex_style & !wparam) | (lparam & wparam) } else { lparam };
                std::mem::replace(&mut t.ex_style, new)
            });
            if (old ^ with_toolbar(ctx, hwnd, |t| t.ex_style)) & TBSTYLE_EX_MIXEDBUTTONS != 0 {
                remeasure(ctx, memory, hwnd);
            }
            invalidate(ctx, hwnd);
            old
        }
        0x455 => with_toolbar(ctx, hwnd, |t| t.ex_style),
        // TB_SETPADDING, TB_GETPADDING
        // TB_GETPADDING, TB_SETPADDING: the room around a button's image
        // and label, 7 x 6 at first; a side of -1 keeps it. TB_SETPADDING
        // answers the old one and leaves the buttons' size to what sizes
        // them next. Windows Server 2022 and 2025, comctl32 versions 5 and
        // 6 (#1040, tb1040.c, run 50547136013): a padding of 20 x 10, then
        // TB_SETBITMAPSIZE 20 x 10, makes buttons 40 x 20, a TBSTYLE_LIST
        // toolbar's 60 x 20; labelled buttons are 13 wider and 4 higher
        // than with 7 x 6.
        0x456 => with_toolbar(ctx, hwnd, |t| t.padding.0 as u16 as u32 | (t.padding.1 as u16 as u32) << 16),
        0x457 => with_toolbar(ctx, hwnd, |t| {
            let old = t.padding.0 as u16 as u32 | (t.padding.1 as u16 as u32) << 16;
            let (cx, cy) = (lparam & 0xFFFF, lparam >> 16);
            if cx != 0xFFFF {
                t.padding.0 = cx as i32;
            }
            if cy != 0xFFFF {
                t.padding.1 = cy as i32;
            }
            old
        }),
        // CCM_SETVERSION, CCM_GETVERSION
        0x2007 | 0x2008 => 5,
        0x400..=0x4FF => 0,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// A toolbar's buttons as its tooltip sees them (#729): command, place,
/// dwData, label and styles.
pub fn tip_buttons(ctx: &ApiContext, hwnd: u32) -> Vec<crate::win32::tooltips::TipButton> {
    let rects = rects(ctx, hwnd);
    with_toolbar(ctx, hwnd, |t| {
        t.buttons
            .iter()
            .zip(rects)
            .map(|(b, rect)| crate::win32::tooltips::TipButton { command: b.command, separator: b.style & BTNS_SEP != 0, rect, data: b.data, label: b.text.clone(), style: b.style, ex_style: t.ex_style })
            .collect()
    })
}

/// Where a toolbar's notifications go (TB_SETPARENT's window, else its
/// parent) and its id.
pub fn toolbar_notify_target(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    notify_parent(ctx, hwnd)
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
    /// Its parts leave room for a size grip without SBARS_SIZEGRIP:
    /// made in a WS_THICKFRAME parent, not CCS_TOP (`grip_room`).
    sizable_parent: bool,
}

fn with_status<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut StatusBar) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().status_bars.entry(hwnd).or_default())
}

/// How much a status bar's last part leaves at its right for the size
/// grip: 18 with SBARS_SIZEGRIP, and without it when the bar was made in
/// a parent with WS_THICKFRAME (not CCS_TOP). Windows Server 2022 and
/// 2025, comctl32 version 5 (#1008; bars985.c, run 50504366329, and
/// bars1008.c, run 50509578644): SB_GETRECT's right is 386 in a client
/// 404 wide, SBARS_SIZEGRIP or not, in a WS_OVERLAPPEDWINDOW and a
/// WS_POPUP | WS_THICKFRAME (268 of 286); 404 under CCS_TOP, in a
/// WS_POPUP, a WS_POPUP | WS_CAPTION, a WS_CHILD of a sizable window, a
/// window that had no WS_THICKFRAME when the bar was made (and has it
/// now); the bar's style does not change.
fn grip_room(style: u32, sizable_parent: bool) -> i32 {
    if style & SBARS_SIZEGRIP != 0 || sizable_parent { 18 } else { 0 }
}

fn status_rects(ctx: &ApiContext, hwnd: u32) -> Vec<Rect> {
    let (width, height) = client(ctx, hwnd);
    let style = style_of(ctx, hwnd);
    let grip = grip_room(style, with_status(ctx, hwnd, |s| s.sizable_parent));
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
        let bar = status_height(ctx, hwnd);
        user::set_window_pos(ctx, memory, hwnd, 0, 0, height - bar, width, bar, 0x4 | 0x10);
    }
    invalidate(ctx, hwnd);
}

/// How high a status bar is: the GUI face's 20, and as much as its font
/// needs: a line and 7 in comctl32 version 5, a line and 4 in version 6
/// (#885; Windows, LABELS guests, run 50394543470: in DejaVu Sans 16, a
/// line of 19, the bar is 26 high and 23). Version 5 again (#985;
/// bars985.c, run 50504366329): in its own font, Segoe UI 9 (lines of
/// 15), 22; in DEFAULT_GUI_FONT (13) 20, in the System font (16) 23.
fn status_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    let line = LabelFont::of_window(ctx, hwnd).height();
    STATUS_HEIGHT.max(line + if ctx.shared.borrow().uxtheme.themed { 4 } else { 7 })
}

fn paint_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let rects = status_rects(ctx, hwnd);
    let status = with_status(ctx, hwnd, |s| s.clone());
    let (width, height) = client(ctx, hwnd);
    let grip = style_of(ctx, hwnd) & SBARS_SIZEGRIP != 0;
    // Each part's text in the bar's font (#885): the one WM_SETFONT gave
    // it, else the GUI face. A bitmap face's line is laid out with the
    // characters it lacks linked as TextOutW draws them (#717); a
    // TrueType font's is drawn on the paint DC afterwards. A tab centres
    // the text after it, two tabs right-align it.
    let font = status_font(ctx, hwnd);
    let parts = status_texts(ctx, &status, &font, &rects);
    let mut on_dc: Vec<(i32, i32, Vec<u16>, Rect)> = Vec::new();
    // In a themed program the bar, its panes and its grip are the
    // theme's (the STATUS class's background, SP_PANE and SP_GRIPPER,
    // the grip its true 16 x 16 in the bottom-right corner, #488), the
    // text in the bar's colour.
    let themed = crate::win32::uxtheme::draws_themed(ctx, hwnd);
    let ink = if themed { crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::Status, 0, 1).map_or(sys_color(18), |l| l.text) } else { sys_color(18) };
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        use crate::win32::uxtheme::{draw, look::Class};
        p.fill(Rect::new(0, 0, width, height), sys_color(15));
        if themed {
            draw::part(p, Class::Status, 0, 1, Rect::new(0, 0, width, height));
        }
        for (rect, part) in rects.iter().zip(&parts) {
            let flags = part.flags;
            if themed {
                if flags & SBT_NOBORDERS == 0 {
                    draw::part(p, Class::Status, 1, 1, *rect);
                }
            } else if flags & SBT_NOBORDERS == 0 {
                p.hline(rect.left, rect.right, rect.top, sys_color(16));
                p.vline(rect.left, rect.top, rect.bottom, sys_color(16));
                p.hline(rect.left, rect.right, rect.bottom - 1, sys_color(20));
                p.vline(rect.right - 1, rect.top, rect.bottom, sys_color(20));
            }
            if flags & SBT_OWNERDRAW != 0 {
                continue;
            }
            let (x, y) = part.at;
            match (&font, &part.line) {
                (LabelFont::Face(face), Some(line)) => {
                    let saved = p.clip.clone();
                    p.clip = p.clip.intersect_rect(&p.device(rect.inflate(-1, -1)));
                    p.line_in(face, x, y, line, ink);
                    p.clip = saved;
                }
                _ => on_dc.push((x, y, part.units.clone(), rect.inflate(-1, -1))),
            }
        }
        if grip && themed {
            draw::part(p, Class::Status, 3, 1, Rect::new(width - 16, height - 16, width, height));
        } else if grip {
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
    for (x, y, units, clip) in on_dc {
        font.draw_on_dc(ctx, memory, hdc, x, y, &units, ink, clip);
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// A status bar part's text laid out to draw.
struct StatusText {
    /// SBT_* of the part.
    flags: u32,
    units: Vec<u16>,
    /// Its bitmap-face layout (None in a TrueType font, drawn on the DC).
    line: Option<crate::win32::ttfont::FaceLine>,
    at: (i32, i32),
}

/// Each part's text in the bar's font, where it is drawn in its part's
/// rectangle: at the left, or centred after a tab, or at the right after
/// two.
fn status_texts(ctx: &ApiContext, status: &StatusBar, font: &LabelFont, rects: &[Rect]) -> Vec<StatusText> {
    rects
        .iter()
        .enumerate()
        .map(|(index, rect)| {
            let (text, flags) = if status.simple { (status.simple_text.clone(), 0) } else { status.texts.get(&(index as u32)).cloned().unwrap_or_default() };
            let tabs = text.iter().take_while(|&&u| u == u16::from(b'\t')).count();
            let units: Vec<u16> = text[tabs..].iter().map(|&u| if u == u16::from(b'\t') { u16::from(b' ') } else { u }).collect();
            let (line, width) = (font.line(ctx, &units), font.width(ctx, &units));
            let x = match tabs {
                0 => rect.left + 4,
                1 => rect.left + (rect.width() - width) / 2,
                _ => rect.right - 4 - width,
            };
            StatusText { flags, units, line, at: (x, rect.top + 2) }
        })
        .collect()
}

/// The font a status bar's text is measured and drawn in (#885): the one
/// WM_SETFONT gave it (DefWindowProc keeps it), else the GUI face. A
/// TrueType font's line is TextOut's in comctl32 version 5 and
/// DrawText's, kerned, in version 6 (LABELS guest on Windows, runs
/// 50367668728 and 50375896949: "AVATAR To office" in DejaVu Sans 16
/// inks 135 pixels in version 5 and 127 in version 6).
pub(crate) fn status_font(ctx: &ApiContext, hwnd: u32) -> LabelFont {
    let font = LabelFont::of_window(ctx, hwnd);
    if ctx.shared.borrow().uxtheme.themed {
        font.drawn()
    } else {
        font
    }
}

/// A status bar's parts as its tooltip sees them (#729): each one's
/// rectangle and text.
pub fn status_parts(ctx: &ApiContext, hwnd: u32) -> Vec<(Rect, Vec<u16>)> {
    let rects = status_rects(ctx, hwnd);
    let status = with_status(ctx, hwnd, |s| s.clone());
    rects
        .into_iter()
        .enumerate()
        .map(|(index, rect)| {
            let text = if status.simple { status.simple_text.clone() } else { status.texts.get(&(index as u32)).map(|t| t.0.clone()).unwrap_or_default() };
            (rect, text)
        })
        .collect()
}

/// A status bar's WM_NCHITTEST at the screen point `lparam` (x and y,
/// 16 bits each) on its size grip: HTBOTTOMRIGHT along its last 17
/// columns, its whole height; in a mirrored bar HTBOTTOMLEFT along the
/// 18 at the screen's left. The window it is in need not be sizable.
/// None elsewhere and without SBARS_SIZEGRIP (Windows Server 2022 and
/// 2025, comctl32 5, a bar 404 wide: 387..403 and, mirrored, 0..17 of
/// the screen; the MIRROR guest's "leftovers", run 50497192720, #845).
pub fn status_grip_hit(gui: &crate::win32::GuiState, hwnd: u32, lparam: u32) -> Option<u32> {
    const HTBOTTOMLEFT: u32 = 16;
    const HTBOTTOMRIGHT: u32 = 17;
    const WS_EX_LAYOUTRTL: u32 = 0x0040_0000;
    let window = gui.window(hwnd)?;
    if window.style & SBARS_SIZEGRIP == 0 {
        return None;
    }
    let rect = user::window_screen_rect(gui, hwnd);
    let (x, y) = (i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
    if y < rect.top || y >= rect.bottom || x < rect.left || x >= rect.right {
        return None;
    }
    if window.ex_style & WS_EX_LAYOUTRTL != 0 {
        (x - rect.left < 18).then_some(HTBOTTOMLEFT)
    } else {
        (rect.right - x <= 17).then_some(HTBOTTOMRIGHT)
    }
}

pub fn status_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // Its tooltip (SBT_TOOLTIPS, #729).
    if let Some(answer) = crate::win32::tooltips::status_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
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
            // The name it is made with is its first part's text
            // (CreateWindowEx(STATUSCLASSNAME, "Ready", ...) shows
            // "Ready" on Windows: the MIRROR guest's run 50470740686).
            give_bar_font(ctx, hwnd);
            let sizable_parent = {
                let shared = ctx.shared.borrow();
                let (parent, style) = shared.gui.window(hwnd).map_or((0, 0), |w| (w.parent, w.style));
                shared.gui.window(parent).is_some_and(|p| p.style & user::WS_THICKFRAME != 0) && style & 3 != CCS_TOP
            };
            with_status(ctx, hwnd, |s| s.sizable_parent = sizable_parent);
            let title = ctx.shared.borrow().gui.window(hwnd).map(|w| unicode::title_units(&w.title)).unwrap_or_default();
            if !title.is_empty() {
                with_status(ctx, hwnd, |s| {
                    s.texts.entry(0).or_insert((title, 0));
                });
            }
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
        // WM_NCHITTEST: the size grip.
        0x0084 => match status_grip_hit(&ctx.shared.borrow().gui, hwnd, lparam) {
            Some(code) => code,
            None => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        },
        0x0014 => 1,
        // WM_SETFONT (#885): the bar keeps the font (DefWindowProc), is
        // as high as it needs and draws its text in it.
        user::WM_SETFONT => {
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            place_status(ctx, memory, hwnd);
            0
        }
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
            let image = ctx.shared.borrow().ext.get::<ImageLists>().get(&args[0]).and_then(|l| Some((l.images.get(args[1] as usize).cloned()?, l.flags)));
            let Some((mut image, flags)) = image else { return ok(0) };
            // ILC_MIRROR: the images are drawn as they are on a mirrored
            // DC, not reflected (comctl32 5 on Windows Server 2022 and
            // 2025; ILD_MIRROR there changes nothing: the MIRROR guest's
            // "leftovers", run 50496433591, #845).
            if flags & ILC_MIRROR != 0 && ctx.shared.borrow().gdi.dcs.get(&args[2]).is_some_and(|dc| dc.attrs.mirrored()) {
                image = reflected(&image);
            }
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
            // A 0 width or height: the system's icon size with
            // DI_DEFAULTSIZE (8), else the icon's own (a 16 x 16 handle,
            // as ExtractIconEx's small ones, stays 16 x 16).
            const DI_DEFAULTSIZE: u32 = 0x0008;
            let (cx, cy) = (args[4] as i32, args[5] as i32);
            let default = args[8] & DI_DEFAULTSIZE != 0;
            let image = match (cx > 0, default) {
                (true, _) => icon_image(ctx, args[3], cx),
                (false, true) => icon_image(ctx, args[3], 32),
                (false, false) => ctx.shared.borrow().gui.icons.get(&args[3]).map(|icon| icon.large.clone()),
            };
            if let Some(image) = image {
                let side = |given: i32, own: i32| if given > 0 { given } else if default { 32 } else { own };
                let size = (side(cx, image.width), side(cy, image.height));
                draw_image(ctx, memory, args[0], args[1] as i32, args[2] as i32, &image, Some(size), false);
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

    /// #845, the MIRROR guest's "leftovers" (run 50496433591, comctl32
    /// 5): an image list made with ILC_MIRROR draws its images as they
    /// are on a mirrored DC (RGBK at 186..189 of a DC 200 wide), one
    /// without it reflected (KBGR); ILD_MIRROR changes neither.
    #[test]
    fn an_ilc_mirror_lists_images_are_not_reflected_on_a_mirrored_dc() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let gdi = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
        };
        let dc = gdi(&mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(&mut memory, "CreateBitmap", &[200, 60, 1, 32, 0]);
        gdi(&mut memory, "SelectObject", &[dc, bitmap]);
        let (r, g, b, k) = (0xFF_0000, 0x00_FF00, 0x00_00FF, 0);
        for (flags, ild, mirrored, want) in [
            (0x20u32, 0u32, false, [r, g, b, k]),
            (0x20, 0, true, [k, b, g, r]),
            (0x20, 0x2000, true, [k, b, g, r]),
            (0x20 | ILC_MIRROR, 0, false, [r, g, b, k]),
            (0x20 | ILC_MIRROR, 0, true, [r, g, b, k]),
            (0x20 | ILC_MIRROR, 0x2000, true, [r, g, b, k]),
        ] {
            let list = dispatch(&ctx, &mut memory, "ImageList_Create", &[4, 1, flags, 1, 1]).unwrap().value;
            ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&list).unwrap().push(vec![IconImage { width: 4, height: 1, pixels: vec![Some(r), Some(g), Some(b), Some(k)] }]);
            gdi(&mut memory, "PatBlt", &[dc, 0, 0, 200, 60, 0x00FF_0062]);
            gdi(&mut memory, "SetLayout", &[dc, u32::from(mirrored)]);
            assert_eq!(dispatch(&ctx, &mut memory, "ImageList_Draw", &[list, 0, dc, 10, 50, ild]).unwrap().value, 1);
            let x = if mirrored { 186 } else { 10 };
            let shared = ctx.shared.borrow();
            let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
            let got: Vec<u32> = (x..x + 4).map(|x| surface.get(x, 50).unwrap() & 0xFF_FFFF).collect();
            assert_eq!(got, want, "flags {flags:x}, ILD {ild:x}, mirrored {mirrored}");
        }
    }

    /// #845, the MIRROR guest's "leftovers" (run 50497192720, comctl32
    /// 5): a status bar 404 wide with SBARS_SIZEGRIP answers
    /// WM_NCHITTEST with HTBOTTOMRIGHT along its last 17 columns, top to
    /// bottom; a mirrored one with HTBOTTOMLEFT along the screen's first
    /// 18; one without the style nothing of its own.
    #[test]
    fn a_status_bars_size_grip_is_at_its_screen_corner() {
        let mut gui = crate::win32::GuiState::default();
        let at = |x: i32, y: i32| (x as u32 & 0xFFFF) | ((y as u32) << 16);
        for (hwnd, style, ex_style) in [(0x1010u32, SBARS_SIZEGRIP, 0u32), (0x1020, SBARS_SIZEGRIP, 0x0040_0000), (0x1030, 0, 0)] {
            gui.windows.push(crate::win32::GuestWindow { hwnd, style, ex_style, x: 108, y: 400, width: 404, height: 22, visible: true, ..Default::default() });
        }
        let sweep = |gui: &crate::win32::GuiState, hwnd: u32, y: i32| -> Vec<(i32, Option<u32>)> {
            let mut changes = Vec::new();
            for x in 0..404 {
                let hit = status_grip_hit(gui, hwnd, at(108 + x, y));
                if changes.last().map(|&(_, h)| h) != Some(hit) {
                    changes.push((x, hit));
                }
            }
            changes
        };
        for y in [421, 410, 400] {
            assert_eq!(sweep(&gui, 0x1010, y), [(0, None), (387, Some(17))], "row {y}");
            assert_eq!(sweep(&gui, 0x1020, y), [(0, Some(16)), (18, None)], "row {y}");
            assert_eq!(sweep(&gui, 0x1030, y), [(0, None)]);
        }
        assert_eq!(status_grip_hit(&gui, 0x1010, at(500, 422)), None, "below it");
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
        let rects = layout(&toolbar, &Metrics::default(), 60, 2);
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

    /// A status bar made with a name shows it in its first part (found
    /// with the MIRROR guest, #845: Windows shows "Ready" for
    /// CreateWindowEx(STATUSCLASSNAME, "Ready", ...), run 50470740686).
    #[test]
    fn a_status_bars_name_is_its_first_parts_text() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "msctls_statusbar32".into(), title: "Ready".into(), ..Default::default() });
        status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
        status_proc(&ctx, &mut memory, hwnd, 0x40D, 0, 0x2_2000); // SB_GETTEXTW
        assert_eq!(unicode::read_wstr(&mut memory, 0x2_2000), "Ready".encode_utf16().collect::<Vec<_>>());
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

    // ── #730: labels ─────────────────────────────────────────────────

    /// A toolbar window of `style` (CCS_NORESIZE: it keeps its size).
    fn labelled_toolbar(ptr: u32, style: u32) -> (ApiContext, crate::win32::nt6::testing::Sparse, u32) {
        let ctx = ApiContext::default();
        let memory = crate::win32::nt6::testing::Sparse::new(ptr);
        let hwnd = 0x700;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            class: "ToolbarWindow32".into(),
            style: style | CCS_NORESIZE | CCS_NODIVIDER,
            width: 600,
            height: 40,
            visible: true,
            ..Default::default()
        });
        (ctx, memory, hwnd)
    }

    /// TB_ADDBUTTONSW of buttons (image, command, style, label).
    fn add_buttons(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, buttons: &[(i32, u32, u8, &str)]) {
        let size = button_size(memory);
        for (n, (image, command, style, text)) in buttons.iter().enumerate() {
            let text_at = 0x3_0000 + n as u32 * 0x100;
            let units: Vec<u16> = text.encode_utf16().collect();
            unicode::write_wide(memory, text_at, &units, true);
            let string = if text.is_empty() { u32::MAX } else { text_at };
            crate::win32::x64::write_struct(memory, &TBBUTTON, 0x2_2000 + n as u32 * size, &[*image as u32, *command, TBSTATE_ENABLED as u32, *style as u32, 0, 0, string]);
        }
        assert_eq!(toolbar_proc(ctx, memory, hwnd, 0x444, buttons.len() as u32, 0x2_2000), 1, "TB_ADDBUTTONSW");
    }

    fn item_rect(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32, index: u32) -> Rect {
        assert_eq!(toolbar_proc(ctx, memory, hwnd, 0x41D, index, 0x2_8000), 1, "TB_GETITEMRECT {index}");
        Rect::new(memory.read_u32(0x2_8000).unwrap() as i32, memory.read_u32(0x2_8004).unwrap() as i32, memory.read_u32(0x2_8008).unwrap() as i32, memory.read_u32(0x2_800C).unwrap() as i32)
    }

    fn size_of_buttons(ctx: &ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, hwnd: u32) -> (i32, i32) {
        let size = toolbar_proc(ctx, memory, hwnd, 0x43A, 0, 0);
        ((size & 0xFFFF) as i32, (size >> 16) as i32)
    }

    fn width_of(ctx: &ApiContext, text: &str) -> i32 {
        label_width(ctx, &LabelFont::default(), &text.encode_utf16().collect::<Vec<u16>>(), false)
    }

    /// #730: OtwForms' raw toolbar: TBSTYLE_LIST, no images (I_IMAGENONE),
    /// BTNS_SHOWTEXT | BTNS_AUTOSIZE. Each button is as wide as its label
    /// with no room for an image: 2 edges, the label and the padding
    /// (Windows, #886); the toolbar's button size is the widest label's
    /// beside an image; TB_GETITEMRECT follows. Both layouts.
    #[test]
    fn a_list_toolbars_autosize_buttons_are_as_wide_as_their_labels() {
        for ptr in [4u32, 8] {
            let (ctx, mut memory, hwnd) = labelled_toolbar(ptr, TBSTYLE_LIST);
            add_buttons(&ctx, &mut memory, hwnd, &[(-2, 701, BTNS_SHOWTEXT | BTNS_AUTOSIZE, NAME), (-2, 702, BTNS_SHOWTEXT | BTNS_AUTOSIZE, "Open")]);
            let (long, short) = (width_of(&ctx, NAME), width_of(&ctx, "Open"));
            assert!(long > short && short > 0);
            let height = 16.max(13) + PAD.1;
            assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (2 * EDGE + 16 + long + PAD.0, height), "{ptr}: TB_GETBUTTONSIZE");
            let first = item_rect(&ctx, &mut memory, hwnd, 0);
            // (2 down: #985.)
            assert_eq!(first, Rect::new(0, 2, 2 * EDGE + long + PAD.0, 2 + height));
            assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1), Rect::new(first.right, 2, first.right + 2 * EDGE + short + PAD.0, 2 + height));
            // TBIF_SIZE gives the width as laid out.
            let info = 0x2_4000;
            let view = crate::win32::x64::View::new(&memory, &TBBUTTONINFO, info);
            view.set(&mut memory, 0, TBBUTTONINFO.size(ptr == 8));
            view.set(&mut memory, 1, 0x40);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x43F, 702, info);
            assert_eq!(view.get32(&mut memory, 6) as i32, 2 * EDGE + short + PAD.0);
        }
    }

    /// #730: labels under the images (no TBSTYLE_LIST): the button is as
    /// wide as the widest label and a text line taller than the image
    /// and its padding; a button without BTNS_AUTOSIZE takes the
    /// toolbar's width. TB_ADDSTRING alone (no buttons yet) makes room
    /// for a line (Wine's test_sizes).
    #[test]
    fn labels_under_the_images_make_the_buttons_taller_and_as_wide_as_the_widest() {
        let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (23, 22), "the default");
        let _ = memory.write_bytes(0x2_1000, b"One\0Two\0\0");
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x41C, 0, 0x2_1000), 0, "TB_ADDSTRINGA");
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (PAD.0 + 16, 16 + PAD.1 + 1 + 13), "a line's room");
        add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, "A rather long label"), (1, 2, 0, "B")]);
        let long = width_of(&ctx, "A rather long label");
        let size = (PAD.0 + long, 16 + PAD.1 + 1 + 13);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), size);
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1), Rect::new(size.0, 2, 2 * size.0, 2 + size.1), "as wide as the widest, 2 down (#985)");
        // TB_SETBUTTONSIZE may crop the text again; never below the image
        // and its padding.
        toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 3 | 3 << 16);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (16 + 7, 16 + 6));
    }

    /// #730: TBSTYLE_EX_MIXEDBUTTONS shows only BTNS_SHOWTEXT labels; a
    /// TB_SETEXTENDEDSTYLE that changes it measures the buttons again,
    /// and its mask (wParam) keeps the other styles.
    #[test]
    fn mixed_buttons_show_only_showtext_labels() {
        let (ctx, mut memory, hwnd) = labelled_toolbar(4, TBSTYLE_LIST);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x454, 0, TBSTYLE_EX_DRAWDDARROWS);
        add_buttons(&ctx, &mut memory, hwnd, &[(-2, 1, BTNS_AUTOSIZE, "Hidden label"), (-2, 2, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Shown")]);
        let with_both = size_of_buttons(&ctx, &mut memory, hwnd);
        assert_eq!(with_both.0, 2 * EDGE + 16 + width_of(&ctx, "Hidden label") + PAD.0);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x454, TBSTYLE_EX_MIXEDBUTTONS, TBSTYLE_EX_MIXEDBUTTONS);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x455, 0, 0), TBSTYLE_EX_MIXEDBUTTONS | TBSTYLE_EX_DRAWDDARROWS, "the mask keeps the others");
        let shown = 2 * EDGE + 16 + width_of(&ctx, "Shown") + PAD.0;
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).0, shown);
        // The first shows no label: the toolbar's width (no BTNS_AUTOSIZE
        // without a label shown); the second its own.
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 0).width(), shown);
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1).width(), 2 * EDGE + width_of(&ctx, "Shown") + PAD.0, "I_IMAGENONE: no room for an image");
        let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
        let m = metrics(&ctx, hwnd);
        let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
        assert!(labels[0].is_none() && labels[1].is_some(), "only BTNS_SHOWTEXT's is drawn");
    }

    /// #730: TB_SETMAXTEXTROWS(0) hides the labels and sizes the buttons
    /// to their images; TB_GETTEXTROWS gives it back. TB_SETBUTTONWIDTH's
    /// limits bound the width.
    #[test]
    fn text_rows_and_button_width_limits_size_the_buttons() {
        let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
        add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, "Properties")]);
        let wide = PAD.0 + width_of(&ctx, "Properties");
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).0, wide);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 30 | 40 << 16), 1, "TB_SETBUTTONWIDTH");
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).0, 40.min(wide).max(30));
        toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 90 | 120 << 16);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).0, 90.max(wide.min(120)));
        toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 0xFFFF | 0xFFFF << 16);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0), 1, "TB_SETMAXTEXTROWS");
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43D, 0, 0), 0, "TB_GETTEXTROWS");
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (PAD.0 + 16, 16 + PAD.1), "the image and its padding");
    }

    /// #730: a toolbar of images alone keeps the sizes it was given
    /// through more buttons and the same TB_SETBITMAPSIZE, and its images
    /// stay centred in their buttons; TB_SETMAXTEXTROWS measures a
    /// TBSTYLE_LIST one again (#1028: Windows Server 2025 and 2022, these
    /// steps in nc1018.c, run 50517496642: 30 x 28, then 43 x 22).
    #[test]
    fn a_toolbar_of_images_alone_keeps_its_sizes() {
        let (ctx, mut memory, hwnd) = labelled_toolbar(4, TBSTYLE_LIST);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 16 | 16 << 16);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 30 | 28 << 16);
        add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, BTNS_AUTOSIZE, ""), (1, 2, 0, "")]);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 16 | 16 << 16);
        add_buttons(&ctx, &mut memory, hwnd, &[(2, 3, 0, "")]);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (30, 28));
        assert_eq!(item_rect(&ctx, &mut memory, hwnd, 0), Rect::new(0, 2, 30, 30), "BTNS_AUTOSIZE without a label, 2 down (#985)");
        let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
        let m = metrics(&ctx, hwnd);
        assert_eq!(image_origin(&toolbar, &m, &toolbar.buttons[1], Rect::new(30, 0, 60, 28), (16, 16)), (37, 6), "centred");
        toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (43, 22), "TB_SETMAXTEXTROWS 0 measures it");
    }

    /// #730: a label's `&` is a mnemonic, not shown; `&&` shows one;
    /// BTNS_NOPREFIX shows them as they are.
    #[test]
    fn a_labels_prefixes_are_taken_out() {
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(shown_label(&units("&File"), false), units("File"));
        assert_eq!(shown_label(&units("Save && &Quit"), false), units("Save & Quit"));
        assert_eq!(shown_label(&units("End&"), false), units("End"));
        assert_eq!(shown_label(&units("&File"), true), units("&File"));
        let ctx = ApiContext::default();
        assert_eq!(label_width(&ctx, &LabelFont::default(), &units("&File"), false), width_of(&ctx, "File"));
    }

    /// #730: where a label and its image go (Wine's TOOLBAR_DrawButton):
    /// a list toolbar's label right of the image place, centred on the
    /// line; else below the image, centred across; a pressed button's one
    /// pixel down and right. A long label is cut with "...".
    #[test]
    fn labels_go_beside_or_below_the_image() {
        let ctx = ApiContext::default();
        let mut toolbar = Toolbar::default();
        toolbar.buttons.push(Button { image: 0, state: TBSTATE_ENABLED, text: "Go".encode_utf16().collect(), ..Default::default() });
        let button = toolbar.buttons[0].clone();
        let rect = Rect::new(10, 2, 70, 23);
        let list = Metrics { list: true, ..Metrics::default() };
        let r = text_rect(&toolbar, &list, &button, rect);
        assert_eq!(r, Rect::new(10 + EDGE + 16 + LIST_GAP + 2, 2, 70 - EDGE, 23));
        assert_eq!(text_origin(&list, r, 12), (r.left, 2 + (21 - 13) / 2));
        assert_eq!(image_origin(&toolbar, &list, &button, rect, (16, 15)), (10 + EDGE + PAD.0 / 2, 2 + PAD.1 / 2));
        let under = Metrics { images: 1, ..Metrics::default() };
        let rect = Rect::new(0, 0, 50, 36);
        let r = text_rect(&toolbar, &under, &button, rect);
        assert_eq!(r, Rect::new(EDGE, PAD.1 / 2 + 16 + 1, 50 - EDGE, 36));
        assert_eq!(text_origin(&under, r, 10), (EDGE + (46 - 10) / 2, r.top));
        assert_eq!(image_origin(&toolbar, &under, &button, rect, (16, 15)), ((50 - 16) / 2, PAD.1 / 2));
        let pressed = Button { state: TBSTATE_ENABLED | TBSTATE_PRESSED, ..button.clone() };
        assert_eq!(text_rect(&toolbar, &under, &pressed, rect), r.offset(1, 1));
        // DT_END_ELLIPSIS.
        let long: Vec<u16> = "Properties of the selection".encode_utf16().collect();
        let cut = fit_label(&ctx, &LabelFont::default(), &long, 40);
        assert!(String::from_utf16_lossy(&cut).ends_with("...") && cut.len() < long.len(), "{}", String::from_utf16_lossy(&cut));
        assert!(width_of(&ctx, &String::from_utf16_lossy(&cut)) <= 40);
        assert_eq!(fit_label(&ctx, &LabelFont::default(), &long, 1000), long);
    }

    /// #730: the labels are drawn in button text; a disabled one
    /// embossed (white one pixel down and right, grey over it), never in
    /// the text colour; each cut at its rectangle. Past the code page
    /// through linked fonts.
    #[test]
    fn labels_are_drawn_enabled_and_disabled() {
        use crate::win32::gfx::Region;
        let ctx = ApiContext::default();
        let face = label_face();
        let units: Vec<u16> = NAME.encode_utf16().collect();
        let line = |ctx: &ApiContext, at: (i32, i32)| vec![LabelLine { units: units.clone(), line: Some(crate::win32::ttfont::FaceLine::new(ctx, face, &units)), at }];
        let clip = Rect::new(4, 2, 4 + crate::win32::ttfont::FaceLine::new(&ctx, face, &units).width(face), 2 + face.height);
        let labels = vec![
            Some(Label { lines: line(&ctx, (4, 2)), clip, disabled: false, indeterminate: false, colour: sys_color(18), highlight: sys_color(20), etched: true }),
            Some(Label { lines: line(&ctx, (4, 22)), clip: clip.offset(0, 20), disabled: true, indeterminate: false, colour: sys_color(18), highlight: sys_color(20), etched: true }),
            Some(Label { lines: line(&ctx, (4, 42)), clip: Rect::new(4, 42, 20, 42 + face.height), disabled: false, indeterminate: false, colour: sys_color(18), highlight: sys_color(20), etched: true }),
        ];
        let (w, h) = (clip.right + 40, 70);
        let mut surface = Surface::new(w, h, 32);
        surface.pixels = vec![0x00C0C0C0; (w * h) as usize];
        let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None };
        draw_labels(&mut p, &labels, &LabelFont::default());
        let count = |rows: std::ops::Range<i32>, cols: std::ops::Range<i32>, colour: u32| {
            rows.flat_map(|y| cols.clone().map(move |x| (x, y))).filter(|&(x, y)| surface.pixels[(y * w + x) as usize] & 0xFFFFFF == colour & 0xFFFFFF).count()
        };
        assert!(count(0..20, 0..w, sys_color(18)) > 20, "the enabled label in button text");
        assert_eq!(count(0..20, clip.right..w, sys_color(18)), 0, "nothing past its rectangle");
        assert!(count(20..40, 0..w, sys_color(16)) > 20, "the disabled one grey");
        assert!(count(20..40, 0..w, sys_color(20)) > 5, "over white");
        assert_eq!(count(20..40, 0..w, sys_color(18)), 0);
        assert!(count(40..60, 0..20, sys_color(18)) > 0 && count(40..60, 20..w, sys_color(18)) == 0, "cut at its rectangle");
    }

    /// #750 with #751: the colours NM_CUSTOMDRAW gives (clrText,
    /// clrBtnHighlight, TBCDRF_NOETCHEDEFFECT) apply to every line of a
    /// wrapped label, and to a TrueType one drawn on the DC (both take
    /// them from `label_colours`).
    #[test]
    fn custom_draw_colours_apply_to_every_line_of_a_label() {
        use crate::win32::gfx::Region;
        let ctx = ApiContext::default();
        let face = label_face();
        let units: Vec<u16> = NAME.encode_utf16().collect();
        let width = crate::win32::ttfont::FaceLine::new(&ctx, face, &units).width(face);
        let lines = (0..2).map(|n| LabelLine { units: units.clone(), line: Some(crate::win32::ttfont::FaceLine::new(&ctx, face, &units)), at: (4, 2 + n * face.height) }).collect();
        let red: Rgb = 0x00FF_0000;
        let label = Label { lines, clip: Rect::new(4, 2, 4 + width, 2 + 2 * face.height), disabled: false, indeterminate: false, colour: red, highlight: sys_color(20), etched: true };
        assert_eq!(label_colours(&label), (red, None));
        let (w, h) = (width + 8, 2 * face.height + 4);
        let mut surface = Surface::new(w, h, 32);
        surface.pixels = vec![0x00C0C0C0; (w * h) as usize];
        let mut p = user::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, w, h)), ox: 0, oy: 0, mirror: None };
        draw_labels(&mut p, &[Some(label)], &LabelFont::default());
        let count = |rows: std::ops::Range<i32>| rows.flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| surface.pixels[(y * w + x) as usize] & 0xFFFFFF == red).count();
        assert!(count(2..2 + face.height) > 10, "the first line in clrText");
        assert!(count(2 + face.height..2 + 2 * face.height) > 10, "the second line in clrText");
        // Disabled: grey, embossed in clrBtnHighlight unless
        // TBCDRF_NOETCHEDEFFECT.
        let blue: Rgb = 0x0000_00FF;
        let disabled = |etched| Label { lines: Vec::new(), clip: Rect::new(0, 0, 0, 0), disabled: true, indeterminate: false, colour: red, highlight: blue, etched };
        assert_eq!(label_colours(&disabled(true)), (sys_color(16), Some(blue)));
        assert_eq!(label_colours(&disabled(false)), (sys_color(16), None));
    }

    // ── #751: the hot button and custom drawing ───────────────────────

    /// The program's window that holds the toolbar, and its procedure.
    const TB_PARENT: u32 = 0x600;
    const TB_PARENT_PROC: u32 = 0x40_6000;
    const TB_HWND: u32 = 0x700;

    /// What the program's window procedure saw: TBN_HOTITEMCHANGE's idOld,
    /// idNew and dwFlags; NM_CUSTOMDRAW's stage, dwItemSpec, uItemState,
    /// rectangle and lItemlParam, and at a button's CDDS_ITEMPREPAINT the
    /// colours, text rectangle and background modes it was given.
    struct TbProgram {
        memory: crate::win32::nt6::testing::Sparse,
        ptr_size: u32,
        hot: Vec<(u32, u32, u32)>,
        refuse_hot: bool,
        drawn: Vec<(u32, u32, u32, Rect, u32)>,
        given: Vec<(ItemColours, Rect, u32, u32)>,
        /// NM_CUSTOMDRAW's answers by stage, and colours it sets at
        /// CDDS_ITEMPREPAINT: (field, COLORREF).
        answers: HashMap<u32, u32>,
        colours: Vec<(usize, u32)>,
        /// #769: the program's window paints its background in this
        /// colour on WM_ERASEBKGND (on the DC given, over its client
        /// area), and what it was sent: the message and the DC's window
        /// origin then.
        background: Option<(ApiContext, Rgb)>,
        erases: Vec<(u32, (i32, i32))>,
        /// #779: the program's window is a rebar: WM_ERASEBKGND goes to
        /// rebar_proc.
        rebar: bool,
    }

    impl TbProgram {
        fn parent_proc(&mut self, msg: u32, wparam: u32, lparam: u32) -> u32 {
            if matches!(msg, 0x0014 | 0x0318) {
                let Some((ctx, colour)) = self.background.clone() else { return 0 };
                let origin = ctx.shared.borrow().gdi.dcs.get(&wparam).map(|dc| dc.attrs.window_org).unwrap();
                self.erases.push((msg, origin));
                if msg == 0x0014 && self.rebar {
                    crate::win32::rebar::rebar_proc(&ctx, self, TB_PARENT, msg, wparam, lparam);
                } else if msg == 0x0014 {
                    gdi::with_dc(&ctx, self, wparam, |target, dctx| {
                        target.fill_rect(dctx.rect(0, 0, 640, 200), &crate::win32::gfx::Fill::Solid(colour), crate::win32::gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
                    });
                }
                return 1;
            }
            if msg != WM_NOTIFY {
                return 0;
            }
            use crate::win32::header::{NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE};
            let code = crate::win32::x64::View::new(self, &crate::win32::x64::NMHDR, lparam).get32(self, 2);
            if code == TBN_HOTITEMCHANGE {
                let view = crate::win32::x64::View::new(self, &NMTBHOTITEM, lparam);
                let seen = (view.get32(self, 4), view.get32(self, 5), view.get32(self, 6));
                self.hot.push(seen);
                return u32::from(self.refuse_hot);
            }
            if code != crate::win32::header::NM_CUSTOMDRAW {
                return 0;
            }
            let view = crate::win32::x64::View::new(self, &NMTBCUSTOMDRAW, lparam);
            let stage = view.get32(self, NMCD_STAGE);
            let rect = gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
            let seen = (stage, view.get32(self, NMCD_ITEM), view.get32(self, NMCD_STATE), rect, view.get32(self, NMCD_LPARAM));
            self.drawn.push(seen);
            if stage == crate::win32::header::CDDS_ITEMPREPAINT {
                let colours = ItemColours {
                    text: view.get32(self, TBCD_TEXT),
                    mark: view.get32(self, TBCD_MARK),
                    text_highlight: view.get32(self, TBCD_TEXT_HIGHLIGHT),
                    face: view.get32(self, TBCD_BTNFACE),
                    highlight: view.get32(self, TBCD_BTNHIGHLIGHT),
                    hot_track: view.get32(self, TBCD_HOTTRACK),
                };
                let text_rect = gdi::read_rect(self, view.at(TBCD_RCTEXT)).unwrap();
                let modes = (view.get32(self, TBCD_STRINGBKMODE), view.get32(self, TBCD_HLSTRINGBKMODE));
                self.given.push((colours, text_rect, modes.0, modes.1));
                for (field, value) in self.colours.clone() {
                    view.set(self, field, value);
                }
            }
            self.answers.get(&stage).copied().unwrap_or(0)
        }

        fn send(&mut self, ctx: &ApiContext, msg: u32, wparam: u32, lparam: u32) -> u32 {
            toolbar_proc(ctx, self, TB_HWND, msg, wparam, lparam)
        }

        /// WM_MOUSEMOVE to (x, y) of the toolbar.
        fn move_to(&mut self, ctx: &ApiContext, x: i32, y: i32) {
            self.send(ctx, 0x0200, 0, (x as u32 & 0xFFFF) | ((y as u32) << 16));
        }

        fn hot_item(&mut self, ctx: &ApiContext) -> i32 {
            self.send(ctx, 0x447, 0, 0) as i32
        }

        /// The toolbar painted: its window's surface.
        fn paint(&mut self, ctx: &ApiContext) -> Surface {
            self.send(ctx, 0x000F, 0, 0);
            ctx.shared.borrow().gdi.surfaces[&TB_PARENT].clone()
        }

        fn rect_of(&mut self, ctx: &ApiContext, index: u32) -> Rect {
            assert_eq!(self.send(ctx, 0x41D, index, 0x2_8000), 1, "TB_GETITEMRECT {index}");
            gdi::read_rect(self, 0x2_8000).unwrap()
        }
    }

    impl GuestMemory for TbProgram {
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
            self.ptr_size
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            assert_eq!(func, TB_PARENT_PROC);
            Some(self.parent_proc(args[1], args[2], args[3]))
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            assert_eq!(func, u64::from(TB_PARENT_PROC));
            Some(u64::from(self.parent_proc(args[1] as u32, args[2] as u32, args[3] as u32)))
        }
    }

    /// A toolbar of `style` in the program's window, both visible, with
    /// buttons (image, command, state, style, label, dwData).
    fn hot_toolbar(ptr_size: u32, style: u32, buttons: &[(i32, u32, u8, u8, &str, u32)]) -> (ApiContext, TbProgram) {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            gui.windows.push(crate::win32::GuestWindow { hwnd: TB_PARENT, wndproc: TB_PARENT_PROC, class: "Program".into(), width: 640, height: 200, visible: true, ..Default::default() });
            gui.windows.push(crate::win32::GuestWindow {
                hwnd: TB_HWND,
                parent: TB_PARENT,
                class: "ToolbarWindow32".into(),
                style: 0x5000_0000 | style | CCS_NORESIZE | CCS_NODIVIDER,
                width: 600,
                height: 40,
                visible: true,
                ..Default::default()
            });
        }
        let mut program = TbProgram {
            memory: crate::win32::nt6::testing::Sparse::new(ptr_size),
            ptr_size,
            hot: Vec::new(),
            refuse_hot: false,
            drawn: Vec::new(),
            given: Vec::new(),
            answers: HashMap::new(),
            colours: Vec::new(),
            background: None,
            erases: Vec::new(),
            rebar: false,
        };
        let size = button_size(&program);
        for (n, (image, command, state, style, text, data)) in buttons.iter().enumerate() {
            let text_at = 0x3_0000 + n as u32 * 0x100;
            let units: Vec<u16> = text.encode_utf16().collect();
            unicode::write_wide(&mut program, text_at, &units, true);
            let string = if text.is_empty() { u32::MAX } else { text_at };
            crate::win32::x64::write_struct(&mut program, &TBBUTTON, 0x2_2000 + n as u32 * size, &[*image as u32, *command, *state as u32, *style as u32, 0, *data, string]);
        }
        assert_eq!(program.send(&ctx, 0x444, buttons.len() as u32, 0x2_2000), 1, "TB_ADDBUTTONSW");
        (ctx, program)
    }

    const HOT_BUTTONS: [(i32, u32, u8, u8, &str, u32); 4] = [
        (0, 101, TBSTATE_ENABLED, 0, "", 0x11),
        (0, 0, 0, BTNS_SEP, "", 0),
        (1, 103, 0, 0, "", 0x33),
        (2, 104, TBSTATE_ENABLED, 0, "", 0x44),
    ];

    fn centre(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    /// #751, as Wine's TOOLBAR_MouseMove and TOOLBAR_SetHotItemEx: in a
    /// flat toolbar the button under the pointer is hot, the parent told
    /// first (TBN_HOTITEMCHANGE: the old and new commands, HICF_MOUSE with
    /// HICF_ENTERING from none, HICF_LEAVING to none); a separator is no
    /// button, a disabled one is told but never hot; the toolbar watches
    /// the pointer leave (TME_LEAVE) and WM_MOUSELEAVE makes none hot.
    /// The parent may refuse. Both layouts.
    #[test]
    fn a_flat_toolbar_makes_the_button_under_the_pointer_hot() {
        for ptr in [4u32, 8] {
            let (ctx, mut program) = hot_toolbar(ptr, TBSTYLE_FLAT, &HOT_BUTTONS);
            let rects: Vec<Rect> = (0..4).map(|i| program.rect_of(&ctx, i)).collect();
            assert_eq!(program.hot_item(&ctx), -1);
            let (x, y) = centre(rects[0]);
            program.move_to(&ctx, x, y);
            assert_eq!(program.hot_item(&ctx), 0, "{ptr}");
            assert_eq!(program.hot, [(0, 101, HICF_MOUSE | HICF_ENTERING)], "{ptr}");
            assert_eq!(ctx.shared.borrow().gui.mouse_leave, TB_HWND, "it watches the pointer leave");
            // The same button again: nothing new.
            program.move_to(&ctx, x + 1, y);
            assert_eq!(program.hot.len(), 1);
            // Over the separator: none.
            let (x, y) = centre(rects[1]);
            program.move_to(&ctx, x, y);
            assert_eq!((program.hot_item(&ctx), program.hot[1]), (-1, (101, 0, HICF_MOUSE | HICF_LEAVING)), "{ptr}");
            // The disabled button: told, not hot.
            let (x, y) = centre(rects[2]);
            program.move_to(&ctx, x, y);
            assert_eq!((program.hot_item(&ctx), program.hot[2]), (-1, (0, 103, HICF_MOUSE | HICF_ENTERING)), "{ptr}");
            let (x, y) = centre(rects[3]);
            program.move_to(&ctx, x, y);
            assert_eq!(program.hot_item(&ctx), 3);
            // The pointer leaves.
            program.send(&ctx, 0x02A3, 0, 0);
            assert_eq!((program.hot_item(&ctx), *program.hot.last().unwrap()), (-1, (104, 0, HICF_MOUSE | HICF_LEAVING)), "{ptr}");
            // The parent refuses: none stays.
            program.refuse_hot = true;
            program.move_to(&ctx, x, y);
            assert_eq!(program.hot_item(&ctx), -1, "refused");
        }
    }

    /// #751: a toolbar neither flat nor themed has no hot button
    /// (TB_GETHOTITEM -1, nothing told) but still watches the pointer
    /// leave; a themed program's toolbar has one, flat or not.
    #[test]
    fn only_a_flat_or_themed_toolbar_has_a_hot_button() {
        let (ctx, mut program) = hot_toolbar(4, 0, &HOT_BUTTONS);
        let (x, y) = centre(program.rect_of(&ctx, 0));
        program.move_to(&ctx, x, y);
        assert_eq!((program.hot_item(&ctx), program.hot.len()), (-1, 0));
        assert_eq!(ctx.shared.borrow().gui.mouse_leave, TB_HWND);
        ctx.shared.borrow_mut().uxtheme.themed = true;
        program.move_to(&ctx, x, y);
        assert_eq!(program.hot_item(&ctx), 0, "themed");
    }

    /// #751, as Wine's TOOLBAR_SetHotItem: TB_SETHOTITEM gives the old hot
    /// index (-1: none) and tells the parent (HICF_OTHER); an index past
    /// the buttons changes nothing; -1 makes none hot. TB_SETHOTITEM2
    /// takes the reason. With anchor highlighting (TB_SETANCHORHIGHLIGHT)
    /// the hot button stays when the pointer leaves the buttons. Buttons
    /// inserted or deleted before it keep it on the same button.
    #[test]
    fn tb_sethotitem_and_anchor_highlighting() {
        let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT, &HOT_BUTTONS);
        assert_eq!(program.send(&ctx, 0x448, 3, 0) as i32, -1, "none was hot");
        assert_eq!((program.hot_item(&ctx), program.hot[0]), (3, (0, 104, HICF_OTHER | HICF_ENTERING)));
        assert_eq!(program.send(&ctx, 0x448, 9, 0), 3, "past the buttons: the hot one");
        assert_eq!(program.hot_item(&ctx), 3);
        assert_eq!(program.send(&ctx, 0x45E, 0, HICF_MOUSE), 3, "TB_SETHOTITEM2");
        assert_eq!(program.hot[1], (104, 101, HICF_MOUSE));
        // A button inserted before it, then deleted.
        crate::win32::x64::write_struct(&mut program, &TBBUTTON, 0x2_2000, &[0, 99, TBSTATE_ENABLED as u32, 0, 0, 0, u32::MAX]);
        program.send(&ctx, 0x443, 0, 0x2_2000);
        assert_eq!(program.hot_item(&ctx), 1, "the same button");
        program.send(&ctx, 0x416, 0, 0);
        assert_eq!(program.hot_item(&ctx), 0);
        assert_eq!(program.send(&ctx, 0x448, u32::MAX, 0), 0);
        assert_eq!(program.hot_item(&ctx), -1);
        // Anchored: the separator and leaving keep it.
        assert_eq!(program.send(&ctx, 0x449, 1, 0), 0, "TB_SETANCHORHIGHLIGHT");
        assert_eq!(program.send(&ctx, 0x44A, 0, 0), 1);
        let rects: Vec<Rect> = (0..2).map(|i| program.rect_of(&ctx, i)).collect();
        let (x, y) = centre(rects[0]);
        program.move_to(&ctx, x, y);
        let (x, y) = centre(rects[1]);
        program.move_to(&ctx, x, y);
        program.send(&ctx, 0x02A3, 0, 0);
        assert_eq!(program.hot_item(&ctx), 0, "anchored");
    }

    fn pixel(s: &Surface, x: i32, y: i32) -> u32 {
        s.get(x, y).unwrap() & 0xFF_FFFF
    }

    fn count(s: &Surface, r: Rect, colour: u32) -> usize {
        (r.left..r.right).flat_map(|x| (r.top..r.bottom).map(move |y| (x, y))).filter(|&(x, y)| pixel(s, x, y) == colour).count()
    }

    /// An image list of `colours.len()` 16 x 15 images, each one colour.
    fn solid_list(ctx: &ApiContext, colours: &[u32]) -> u32 {
        let mut list = ImageList::new(16, 15, 0, 4, 4);
        list.push(colours.iter().map(|&c| IconImage { width: 16, height: 15, pixels: vec![Some(c); 16 * 15] }).collect());
        add_image_list(ctx, list)
    }

    /// #751, as Wine's TOOLBAR_DrawFrame: a flat toolbar's hot button is
    /// raised (BDR_RAISEDINNER: white top and left, shadow bottom and
    /// right), the others flat; its image comes from the hot list
    /// (TB_SETHOTIMAGELIST). Themed, the hot button is the theme's
    /// TP_BUTTON in TS_HOT.
    #[test]
    fn the_hot_button_is_raised_and_shows_its_hot_image() {
        let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT, &HOT_BUTTONS);
        let (normal, hot) = (solid_list(&ctx, &[0x0000FF, 0x0000FF, 0x0000FF]), solid_list(&ctx, &[0xFF0000, 0xFF0000, 0xFF0000]));
        program.send(&ctx, 0x430, 0, normal);
        program.send(&ctx, 0x434, 0, hot);
        let r = program.rect_of(&ctx, 0);
        let s = program.paint(&ctx);
        assert_eq!((pixel(&s, r.left, r.top), pixel(&s, r.right - 1, r.bottom - 1)), (sys_color(15), sys_color(15)), "not hot: flat");
        let (cx, cy) = centre(r);
        assert_eq!(pixel(&s, cx, cy), 0x0000FF, "its image");
        program.move_to(&ctx, cx, cy);
        let s = program.paint(&ctx);
        assert_eq!((pixel(&s, r.left, r.top + 3), pixel(&s, r.left + 3, r.top)), (sys_color(20), sys_color(20)), "white top and left");
        assert_eq!((pixel(&s, r.right - 1, r.top + 3), pixel(&s, r.left + 3, r.bottom - 1)), (sys_color(16), sys_color(16)), "shadow right and bottom");
        assert_eq!(pixel(&s, cx, cy), 0xFF0000, "the hot image");
        let other = program.rect_of(&ctx, 3);
        assert_eq!(pixel(&s, centre(other).0, centre(other).1), 0x0000FF, "the others' images");
        // Themed: the theme's hot button under the image.
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let s = program.paint(&ctx);
        use crate::win32::uxtheme::look;
        let mut want = Surface::new(r.width(), r.height(), 32);
        let mut p = user::Painter { surface: &mut want, clip: crate::win32::gfx::Region::from_rect(Rect::new(0, 0, r.width(), r.height())), ox: 0, oy: 0, mirror: None };
        p.fill(Rect::new(0, 0, r.width(), r.height()), sys_color(15));
        crate::win32::uxtheme::draw::draw(&mut p, &look::look(look::Class::Toolbar, 1, 2).unwrap(), Rect::new(0, 0, r.width(), r.height()));
        for (x, y) in [(1, r.height() / 2), (r.width() / 2, 1), (2, 2), (r.width() - 2, r.height() - 2)] {
            assert_eq!(pixel(&s, r.left + x, r.top + y), pixel(&want, x, y), "the theme's at {x}, {y}");
        }
        assert_ne!(pixel(&want, 2, 2), sys_color(15), "the theme's hot look shows");
    }

    /// #751, as Wine's TOOLBAR_Refresh and TOOLBAR_DrawButton: painting
    /// asks the parent NM_CUSTOMDRAW with an NMTBCUSTOMDRAW: the whole
    /// (CDDS_PREPAINT, the client rectangle, nothing else); answered
    /// CDRF_NOTIFYITEMDRAW, each button but separators (CDDS_ITEMPREPAINT:
    /// its rectangle, command, CDIS_* state and dwData, the system's
    /// colours, its text rectangle, TRANSPARENT and OPAQUE); post-paints
    /// when asked for; a skipped button (CDRF_SKIPDEFAULT) gets none.
    /// Both layouts.
    #[test]
    fn a_toolbar_asks_its_parent_to_custom_draw() {
        use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT};
        assert_eq!((NMTBCUSTOMDRAW.size(false), NMTBCUSTOMDRAW.size(true)), (112, 160));
        assert_eq!((NMTBHOTITEM.size(false), NMTBHOTITEM.size(true)), (24, 40));
        for ptr in [4u32, 8] {
            let mut buttons = HOT_BUTTONS;
            buttons[3].2 |= TBSTATE_CHECKED;
            let (ctx, mut program) = hot_toolbar(ptr, TBSTYLE_FLAT, &buttons);
            let rects: Vec<Rect> = (0..4).map(|i| program.rect_of(&ctx, i)).collect();
            let (x, y) = centre(rects[0]);
            program.move_to(&ctx, x, y);
            program.paint(&ctx);
            assert_eq!(program.drawn, [(CDDS_PREPAINT, 0, 0, Rect::new(0, 0, 600, 40), 0)], "{ptr}: the whole only");
            program.drawn.clear();
            program.answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
            program.answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYPOSTPAINT);
            program.paint(&ctx);
            let client = Rect::new(0, 0, 600, 40);
            assert_eq!(
                program.drawn,
                [
                    (CDDS_PREPAINT, 0, 0, client, 0),
                    (CDDS_ITEMPREPAINT, 101, CDIS_HOT, rects[0], 0x11),
                    (CDDS_ITEMPOSTPAINT, 101, CDIS_HOT, rects[0], 0x11),
                    (CDDS_ITEMPREPAINT, 103, CDIS_DISABLED, rects[2], 0x33),
                    (CDDS_ITEMPOSTPAINT, 103, CDIS_DISABLED, rects[2], 0x33),
                    (CDDS_ITEMPREPAINT, 104, CDIS_CHECKED, rects[3], 0x44),
                    (CDDS_ITEMPOSTPAINT, 104, CDIS_CHECKED, rects[3], 0x44),
                    (CDDS_POSTPAINT, 0, 0, client, 0),
                ],
                "{ptr}"
            );
            let (colours, text_rect, mode, hl_mode) = program.given[0];
            assert_eq!(colours, ItemColours::default(), "{ptr}");
            assert_eq!(colours.text, crate::win32::gfx::rgb_to_colorref(sys_color(18)));
            assert_eq!((mode, hl_mode), (1, 2), "TRANSPARENT, OPAQUE");
            assert!(rects[0].contains(text_rect.left, text_rect.top), "{text_rect:?} in {:?}", rects[0]);
            program.drawn.clear();
            program.answers.insert(CDDS_ITEMPREPAINT, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTPAINT);
            program.paint(&ctx);
            assert!(program.drawn.iter().all(|d| d.0 != CDDS_ITEMPOSTPAINT), "skipped: no post-paint");
        }
    }

    /// #751: what the parent answers changes the drawing: CDRF_SKIPDEFAULT
    /// at CDDS_PREPAINT draws no buttons (the checked one's pattern gone)
    /// and asks no more; at CDDS_ITEMPREPAINT that button alone; its
    /// clrText colours the label; TBCDRF_HILITEHOTTRACK fills the hot
    /// button with clrHighlightHotTrack and writes its label in
    /// clrTextHighlight; TBCDRF_NOEDGES leaves the hot button flat; a
    /// changed clrBtnFace is the checked button's face.
    #[test]
    fn custom_draw_answers_change_how_buttons_are_drawn() {
        use crate::win32::gfx::rgb_to_colorref;
        use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_SKIPDEFAULT};
        let buttons = [(-2, 1, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0), (-2, 2, TBSTATE_ENABLED | TBSTATE_CHECKED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Save", 0)];
        let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT | TBSTYLE_LIST, &buttons);
        let (open, save) = (program.rect_of(&ctx, 0), program.rect_of(&ctx, 1));
        let s = program.paint(&ctx);
        assert!(count(&s, open, sys_color(18)) > 10, "its label in button text");
        assert!(count(&s, save, 0xE0E0E0) > 50, "the checked one's pattern");
        program.answers.insert(CDDS_PREPAINT, CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW);
        let s = program.paint(&ctx);
        assert_eq!((count(&s, open, sys_color(18)), count(&s, save, 0xE0E0E0)), (0, 0), "no buttons drawn");
        assert_eq!(program.drawn.iter().filter(|d| d.0 == CDDS_ITEMPREPAINT).count(), 0, "nor asked about");
        program.answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
        // clrText and clrBtnFace.
        program.colours = vec![(TBCD_TEXT, rgb_to_colorref(0xCC0000)), (TBCD_BTNFACE, rgb_to_colorref(0x00CC00))];
        let s = program.paint(&ctx);
        assert!(count(&s, open, 0xCC0000) > 10 && count(&s, open, sys_color(18)) == 0, "the parent's text colour");
        assert!(count(&s, save, 0x00CC00) > 50, "the parent's face colour");
        // TBCDRF_HILITEHOTTRACK on the hot button.
        let (x, y) = centre(open);
        program.move_to(&ctx, x, y);
        program.colours = vec![(TBCD_HOTTRACK, rgb_to_colorref(0x0000CC)), (TBCD_TEXT_HIGHLIGHT, rgb_to_colorref(0xFFFF00))];
        program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_HILITEHOTTRACK);
        let s = program.paint(&ctx);
        assert!(count(&s, open, 0x0000CC) > 50, "clrHighlightHotTrack behind it");
        assert!(count(&s, open, 0xFFFF00) > 10, "its label in clrTextHighlight");
        assert_eq!(count(&s, save, 0x0000CC), 0, "only the hot one");
        // TBCDRF_NOEDGES: no raised frame.
        program.colours.clear();
        program.answers.insert(CDDS_ITEMPREPAINT, 0);
        let s = program.paint(&ctx);
        assert_eq!(pixel(&s, open.right - 1, open.top + 3), sys_color(16), "raised");
        program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_NOEDGES);
        let s = program.paint(&ctx);
        assert_eq!(pixel(&s, open.right - 1, open.top + 3), sys_color(15), "TBCDRF_NOEDGES");
        // CDRF_SKIPDEFAULT for a button: it alone is not drawn.
        program.answers.insert(CDDS_ITEMPREPAINT, CDRF_SKIPDEFAULT);
        let s = program.paint(&ctx);
        assert_eq!(count(&s, open, sys_color(18)) + count(&s, save, 0xE0E0E0), 0, "neither drawn");
    }

    /// The toolbar invalidated and painted (its images go through the
    /// paint DC, clipped to what is invalid).
    fn repaint(ctx: &ApiContext, program: &mut TbProgram) -> Surface {
        invalidate(ctx, TB_HWND);
        program.paint(ctx)
    }

    // ── #769: erase stages, a transparent background, marked buttons ─

    /// #769, as Wine's TOOLBAR_DoEraseBackground: a TBSTYLE_CUSTOMERASE
    /// toolbar asks its parent CDDS_PREERASE (only the DC, the rest
    /// zero) before CDDS_PREPAINT, and CDDS_POSTERASE after the
    /// background when answered CDRF_NOTIFYPOSTERASE; CDRF_SKIPDEFAULT
    /// leaves the background to the parent. Without the style, no erase
    /// stages. Both layouts.
    #[test]
    fn a_custom_erase_toolbar_asks_its_parent_around_the_background() {
        use crate::win32::header::{CDDS_PREPAINT, CDRF_SKIPDEFAULT};
        let zero = Rect::new(0, 0, 0, 0);
        for ptr in [4u32, 8] {
            let (ctx, mut program) = hot_toolbar(ptr, TBSTYLE_FLAT, &HOT_BUTTONS);
            repaint(&ctx, &mut program);
            assert_eq!(program.drawn.iter().map(|d| d.0).collect::<Vec<_>>(), [CDDS_PREPAINT], "{ptr}: no erase stages");

            let (ctx, mut program) = hot_toolbar(ptr, TBSTYLE_FLAT | TBSTYLE_CUSTOMERASE, &HOT_BUTTONS);
            repaint(&ctx, &mut program);
            assert_eq!(program.drawn[..2], [(CDDS_PREERASE, 0, 0, zero, 0), (CDDS_PREPAINT, 0, 0, Rect::new(0, 0, 600, 40), 0)], "{ptr}");
            program.drawn.clear();
            program.answers.insert(CDDS_PREERASE, CDRF_NOTIFYPOSTERASE);
            repaint(&ctx, &mut program);
            assert_eq!(program.drawn.iter().map(|d| d.0).collect::<Vec<_>>(), [CDDS_PREERASE, CDDS_POSTERASE, CDDS_PREPAINT], "{ptr}");
            assert_eq!(program.drawn[1], (CDDS_POSTERASE, 0, 0, zero, 0));
            // Skipped: the parent erased; what was there stays.
            program.drawn.clear();
            program.answers.insert(CDDS_PREERASE, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTERASE);
            ctx.shared.borrow_mut().gdi.surfaces.get_mut(&TB_PARENT).unwrap().put(590, 30, 0x123456);
            let s = repaint(&ctx, &mut program);
            assert_eq!(pixel(&s, 590, 30), 0x123456, "{ptr}: not erased");
            assert_eq!(program.drawn.iter().map(|d| d.0).collect::<Vec<_>>(), [CDDS_PREERASE, CDDS_PREPAINT], "{ptr}: no CDDS_POSTERASE");
            program.answers.clear();
            let s = repaint(&ctx, &mut program);
            assert_eq!(pixel(&s, 590, 30), sys_color(15), "{ptr}: erased");
        }
    }

    /// #769: a TBSTYLE_TRANSPARENT toolbar's parent draws its background
    /// under it: WM_ERASEBKGND on the toolbar's DC with its origin moved
    /// by the toolbar's place in the parent (Wine's OffsetWindowOrgEx),
    /// put back after; in a themed program WM_PRINTCLIENT too (as
    /// DrawThemeParentBackground). Its buttons are drawn over it. A
    /// toolbar without the style is the face colour and asks nothing,
    /// unless themed (#780: Wine's TOOLBAR_IsThemed): then the parent
    /// draws under it all the same, but not when SetWindowTheme turned
    /// its theme off.
    #[test]
    fn a_transparent_toolbars_parent_draws_its_background() {
        for (transparent, themed) in [(true, false), (true, true), (false, false), (false, true)] {
            let style = TBSTYLE_FLAT | TBSTYLE_LIST | if transparent { TBSTYLE_TRANSPARENT } else { 0 };
            let (ctx, mut program) = hot_toolbar(4, style, &[(-2, 1, TBSTATE_ENABLED | TBSTATE_CHECKED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0)]);
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            {
                let mut shared = ctx.shared.borrow_mut();
                let window = shared.gui.window_mut(TB_HWND).unwrap();
                window.x = 20;
                window.y = 30;
            }
            program.background = Some((ctx.clone(), 0x336699));
            let open = program.rect_of(&ctx, 0);
            if !transparent && themed {
                ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(TB_HWND);
                repaint(&ctx, &mut program);
                assert_eq!(program.erases, [], "themed off");
                ctx.shared.borrow_mut().uxtheme.unthemed_windows.clear();
            }
            let s = repaint(&ctx, &mut program);
            let at = |x: i32, y: i32| pixel(&s, 20 + x, 30 + y);
            let label = format!("transparent {transparent} themed {themed}");
            if !transparent && !themed {
                assert_eq!(program.erases, [], "{label}");
                assert_eq!(at(590, 30), sys_color(15), "{label}");
                continue;
            }
            let mut wanted = vec![(0x0014, (20, 30))];
            if themed {
                wanted.push((0x0318, (20, 30)));
            }
            assert_eq!(program.erases, wanted, "{label}");
            assert_eq!(at(590, 30), 0x336699, "{label}: the parent's colour beside the buttons");
            assert_eq!(at(0, 39), 0x336699, "{label}: to the toolbar's corner");
            assert_ne!(at(-1, -1), 0x336699, "{label}: nothing outside the toolbar");
            assert!(count(&s, open.offset(20, 30), sys_color(18)) > 10, "{label}: its label over it");
            assert!(program.erases.len() < 3);
        }
    }

    /// #780, as Wine's TOOLBAR_NCCreate: a TBSTYLE_FLAT toolbar made
    /// with neither CCS_TOP nor CCS_NOMOVEY gets TBSTYLE_TRANSPARENT (and
    /// CCS_TOP); with either (CCS_BOTTOM is both), or not flat, it keeps
    /// its style but for CCS_TOP.
    #[test]
    fn a_flat_toolbar_is_made_transparent() {
        for (given, wanted) in [
            (TBSTYLE_FLAT, TBSTYLE_FLAT | TBSTYLE_TRANSPARENT | CCS_TOP),
            (TBSTYLE_FLAT | TBSTYLE_LIST | CCS_NORESIZE, TBSTYLE_FLAT | TBSTYLE_LIST | CCS_NORESIZE | TBSTYLE_TRANSPARENT | CCS_TOP),
            (TBSTYLE_FLAT | CCS_TOP, TBSTYLE_FLAT | CCS_TOP),
            (TBSTYLE_FLAT | CCS_NOMOVEY, TBSTYLE_FLAT | CCS_NOMOVEY),
            (TBSTYLE_FLAT | CCS_TOP | CCS_NOMOVEY, TBSTYLE_FLAT | CCS_TOP | CCS_NOMOVEY),
            (TBSTYLE_LIST, TBSTYLE_LIST | CCS_TOP),
        ] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: TB_HWND, class: "ToolbarWindow32".into(), style: 0x5000_0000 | given, ..Default::default() });
            toolbar_proc(&ctx, &mut memory, TB_HWND, user::WM_NCCREATE, 0, 0);
            assert_eq!(style_of(&ctx, TB_HWND), 0x5000_0000 | wanted, "{given:#x}");
        }
    }

    /// #779, #780: a flat toolbar in a rebar's band (made transparent at
    /// creation) shows the band's colour round its buttons: the rebar's
    /// WM_ERASEBKGND on the toolbar's DC fills the band with its clrBack
    /// where the toolbar is.
    #[test]
    fn a_flat_toolbar_in_a_band_shows_the_bands_colour() {
        let buttons = [(-2, 1, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0)];
        let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT | TBSTYLE_LIST, &buttons);
        toolbar_proc(&ctx, &mut program, TB_HWND, user::WM_NCCREATE, 0, 0);
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = shared.gui.window_mut(TB_HWND).unwrap();
            (window.x, window.y) = (20, 2);
        }
        // The toolbar's band first: it takes the room the other leaves
        // (Wine's REBAR_FindBandToGrow), the other at the bar's end.
        crate::win32::rebar::test_band(&ctx, TB_PARENT, TB_HWND, (300, 60), 0xCC8833);
        crate::win32::rebar::test_band(&ctx, TB_PARENT, 0, (10, 60), 0x00AA00);
        program.background = Some((ctx.clone(), 0));
        program.rebar = true;
        let open = program.rect_of(&ctx, 0);
        let s = repaint(&ctx, &mut program);
        assert_eq!(program.erases, [(0x0014, (20, 2))]);
        let at = |x: i32, y: i32| pixel(&s, 20 + x, 2 + y);
        assert_eq!((at(590, 30), at(0, 39)), (0xCC8833, 0xCC8833), "the band's colour beside the buttons");
        assert_ne!(pixel(&s, 5, 50), 0x00AA00, "the rebar's own pixels not drawn on");
        assert!(count(&s, open.offset(20, 2), sys_color(18)) > 10, "its label over it");
    }

    /// #769, as Wine's TOOLBAR_MarkButton, TOOLBAR_DrawString and
    /// TOOLBAR_DrawImage: TB_MARKBUTTON marks a button (TBSTATE_MARKED,
    /// TB_ISBUTTONHIGHLIGHTED) and takes the mark off; the parent sees
    /// CDIS_MARKED; its label is drawn in clrTextHighlight on clrMark and
    /// its image blended half with the highlight colour, but with
    /// TBCDRF_NOMARK as any other. An unknown command is refused.
    #[test]
    fn a_marked_button_is_highlighted() {
        use crate::win32::gfx::rgb_to_colorref;
        use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
        let buttons = [(0, 1, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0), (0, 2, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Save", 0)];
        let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT | TBSTYLE_LIST, &buttons);
        let blue = solid_list(&ctx, &[0x0000FF]);
        program.send(&ctx, 0x430, 0, blue);
        assert_eq!(program.send(&ctx, 0x406, 2, 1), 1, "TB_MARKBUTTON");
        assert_eq!(program.send(&ctx, 0x406, 99, 1), 0, "no such button");
        assert_eq!(program.send(&ctx, 0x40E, 2, 0), 1, "TB_ISBUTTONHIGHLIGHTED");
        assert_eq!(program.send(&ctx, 0x40E, 1, 0), 0);
        assert_eq!(program.send(&ctx, 0x412, 2, 0) as u8, TBSTATE_ENABLED | TBSTATE_MARKED, "TB_GETSTATE");
        program.answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
        program.colours = vec![(TBCD_MARK, rgb_to_colorref(0x00AA00)), (TBCD_TEXT_HIGHLIGHT, rgb_to_colorref(0xFFFF00))];
        let (open, save) = (program.rect_of(&ctx, 0), program.rect_of(&ctx, 1));
        let s = repaint(&ctx, &mut program);
        let states: Vec<u32> = program.drawn.iter().filter(|d| d.0 == CDDS_ITEMPREPAINT).map(|d| d.2).collect();
        assert_eq!(states, [0, CDIS_MARKED]);
        assert!(count(&s, save, 0x00AA00) > 20, "clrMark behind its label");
        assert!(count(&s, save, 0xFFFF00) > 10, "its label in clrTextHighlight");
        assert_eq!(count(&s, open, 0x00AA00) + count(&s, open, 0xFFFF00), 0, "the other plain");
        let half = |a: u32, b: u32| ((a >> 16 & 0xFF) + (b >> 16 & 0xFF)) / 2 << 16 | ((a >> 8 & 0xFF) + (b >> 8 & 0xFF)) / 2 << 8 | ((a & 0xFF) + (b & 0xFF)) / 2;
        let blended = half(0x0000FF, sys_color(13));
        assert!(count(&s, save, blended) >= 16 * 15, "its image blended with the highlight");
        assert!(count(&s, open, 0x0000FF) >= 16 * 15, "the other's image as it is");
        // TBCDRF_NOMARK: as any other.
        program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_NOMARK);
        let s = repaint(&ctx, &mut program);
        assert_eq!(count(&s, save, 0x00AA00) + count(&s, save, 0xFFFF00) + count(&s, save, blended), 0, "TBCDRF_NOMARK");
        assert!(count(&s, save, 0x0000FF) >= 16 * 15);
        // The mark off.
        program.answers.remove(&CDDS_ITEMPREPAINT);
        assert_eq!(program.send(&ctx, 0x406, 2, 0), 1);
        assert_eq!(program.send(&ctx, 0x40E, 2, 0), 0);
        let s = repaint(&ctx, &mut program);
        assert_eq!(count(&s, save, 0x00AA00), 0, "unmarked");
    }

    /// #769: TBCDRF_BLENDICON blends a button's image half with what is
    /// under it (the face here); TBCDRF_USECDCOLORS makes a themed
    /// program's toolbar use the parent's clrText, which it otherwise
    /// leaves for the theme's (unthemed it is always used).
    #[test]
    fn blendicon_and_usecdcolors_answers() {
        use crate::win32::gfx::rgb_to_colorref;
        use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
        let buttons = [(0, 1, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0)];
        let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT | TBSTYLE_LIST, &buttons);
        let list = solid_list(&ctx, &[0x0000FF]);
        program.send(&ctx, 0x430, 0, list);
        let open = program.rect_of(&ctx, 0);
        program.answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
        program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_BLENDICON);
        let s = repaint(&ctx, &mut program);
        let half = ((sys_color(15) >> 16 & 0xFF) / 2) << 16 | ((sys_color(15) >> 8 & 0xFF) / 2) << 8 | ((sys_color(15) & 0xFF) + 0xFF) / 2;
        assert!(count(&s, open, half) >= 16 * 15, "half the face");
        assert_eq!(count(&s, open, 0x0000FF), 0);
        // clrText: unthemed it shows; themed only with TBCDRF_USECDCOLORS.
        program.colours = vec![(TBCD_TEXT, rgb_to_colorref(0xCC0000))];
        program.answers.insert(CDDS_ITEMPREPAINT, 0);
        let s = repaint(&ctx, &mut program);
        assert!(count(&s, open, 0xCC0000) > 10, "unthemed: the parent's colour");
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let s = repaint(&ctx, &mut program);
        assert_eq!(count(&s, open, 0xCC0000), 0, "themed: the theme's");
        assert!(count(&s, open, sys_color(18)) > 10);
        program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_USECDCOLORS);
        let s = repaint(&ctx, &mut program);
        assert!(count(&s, open, 0xCC0000) > 10, "TBCDRF_USECDCOLORS");
    }

    // ── #750: WM_SETFONT and text rows ───────────────────────────────

    fn font(ctx: &ApiContext, face: &str, height: i32) -> u32 {
        let lf = gdi::LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: face.as_bytes().to_vec() };
        ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Font(lf))
    }

    /// #750: WM_SETFONT gives the toolbar a font: WM_GETFONT gives it
    /// back, the labels are measured again in it and the buttons sized to
    /// them (TOOLBAR_SetFont, TOOLBAR_CalcToolbar), a line as tall as the
    /// font's; WM_SETFONT(0) goes back to the GUI face. A raster face
    /// (MS Sans Serif at 24 pixels) is OTW's bitmap face of that size.
    #[test]
    fn a_toolbar_measures_its_labels_in_the_font_wm_setfont_gives() {
        let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
        add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, "Properties"), (1, 2, 0, "Go")]);
        let small = size_of_buttons(&ctx, &mut memory, hwnd);
        assert_eq!(small, (PAD.0 + width_of(&ctx, "Properties"), 16 + PAD.1 + 1 + 13));
        let big = font(&ctx, "MS Sans Serif", -24);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, big, 1), 0);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), big, "WM_GETFONT");
        let face = ctx.shared.borrow().gdi.font(big).face();
        assert!(face.height > 13, "a bigger face: {}", face.height);
        let units: Vec<u16> = "Properties".encode_utf16().collect();
        let wide = crate::win32::ttfont::FaceLine::new(&ctx, face, &units).width(face);
        assert!(wide > small.0 - PAD.0);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (PAD.0 + wide, 16 + PAD.1 + 1 + face.height));
        let m = metrics(&ctx, hwnd);
        assert_eq!(m.text_height, face.height);
        let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
        let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
        let line = &labels[0].as_ref().unwrap().lines[0];
        assert_eq!(line.units, units, "whole in the bigger button");
        assert_eq!(line.line.as_ref().unwrap().width(face), wide, "laid out in the font's face");
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, 0, 1);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), small, "the default again");
    }

    /// #750: a TrueType font (DejaVu Sans) measures a label as
    /// GetTextExtentPoint32W does, a line as tall as its tmHeight, and its
    /// labels are drawn on the DC (no bitmap-face layout).
    #[test]
    fn a_toolbar_in_a_truetype_font_measures_as_gdi_does() {
        let (ctx, mut memory, hwnd) = labelled_toolbar(8, TBSTYLE_LIST);
        let dejavu = font(&ctx, "DejaVu Sans", -20);
        let Some(truetype) = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).filter(|f| f.face.win_family == "DejaVu Sans") else {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        };
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 0);
        add_buttons(&ctx, &mut memory, hwnd, &[(-2, 1, BTNS_SHOWTEXT | BTNS_AUTOSIZE, NAME)]);
        let units: Vec<u16> = NAME.encode_utf16().collect();
        let width = crate::win32::ttfont::font_text_width(&ctx, dejavu, &units);
        let height = truetype.text_metrics().height;
        assert!(height > 13);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (2 * EDGE + 16 + width + PAD.0, height + PAD.1));
        let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
        let m = metrics(&ctx, hwnd);
        let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
        let line = &labels[0].as_ref().unwrap().lines[0];
        assert!(line.line.is_none(), "drawn on the DC");
        assert_eq!(line.units, units);
    }

    /// #866: a toolbar's button text is DrawText's line in both versions
    /// of comctl32, kerned, and the button is sized by it (Windows,
    /// LABELS guests, run 50367668728: "AVATAR To office" in DejaVu Sans
    /// 16 inks 127 pixels, DrawTextW's, and a TBSTYLE_LIST button is
    /// DT_CALCRECT's 128 and 11 wide where GetTextExtentPoint32W gives
    /// 136).
    #[test]
    fn a_toolbars_label_is_draw_texts_line() {
        let (ctx, mut memory, hwnd) = labelled_toolbar(8, TBSTYLE_LIST);
        let dejavu = font(&ctx, "DejaVu Sans", -16);
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        let units: Vec<u16> = "AVATAR To office".encode_utf16().collect();
        let extent = crate::win32::ttfont::font_text_width(&ctx, dejavu, &units);
        let drawn = crate::win32::gdi::font_draw_text_width(&ctx, dejavu, &units).unwrap();
        assert!(drawn < extent, "the line is kerned: {drawn} for {extent}");
        // A font as a rebar has it measures as TextOut; a toolbar's as
        // DrawText.
        assert_eq!(LabelFont::of(&ctx, dejavu).width(&ctx, &units), extent);
        assert_eq!(LabelFont::of(&ctx, dejavu).drawn().width(&ctx, &units), drawn);
        assert!(matches!(LabelFont::default().drawn(), LabelFont::Face(_)), "a bitmap face stays one");
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 0);
        assert_eq!(metrics(&ctx, hwnd).font.width(&ctx, &units), drawn);
        add_buttons(&ctx, &mut memory, hwnd, &[(-2, 1, BTNS_SHOWTEXT | BTNS_AUTOSIZE, "AVATAR To office")]);
        assert_eq!(with_toolbar(&ctx, hwnd, |t| t.buttons[0].label_width), drawn);
    }

    /// #887, as Windows (LABELS6 guest, run 50394543470): BCM_GETIDEALSIZE
    /// measures a button's label as DT_CALCRECT does, kerned: "AVATAR To
    /// office" in DejaVu Sans 16, 128 wide where GetTextExtentPoint32W
    /// gives 136, makes a push button 136 x 27 and a check box 148 x 21.
    #[test]
    fn bcm_getidealsize_measures_a_kerned_label_as_dt_calcrect() {
        let ctx = ApiContext::default();
        let dejavu = font(&ctx, "DejaVu Sans", -16);
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        ctx.shared.borrow_mut().uxtheme.themed = true;
        for (hwnd, style, size) in [(0x900, 0x0, (136, 27)), (0x904, 0x3, (148, 21)), (0x908, 0x3 | 0x1000, (154, 27))] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "Button".into(), style: user::WS_CHILD | style, title: "AVATAR To office".into(), font: dejavu, width: 50, height: 20, ..Default::default() });
            assert_eq!(crate::win32::controls::button_ideal_size(&ctx, hwnd), Some(size), "style {style:#x}");
        }
    }

    /// #886, as Windows (LABELS and LABELS6 guests, run 50394543470,
    /// "nnnnn mm nnnnnn" 150 wide in DejaVu Sans 16, a line of 19): a
    /// TBSTYLE_LIST toolbar's BTNS_AUTOSIZE button without an image
    /// (I_IMAGENONE) is its label and 11 wide (161), with or without an
    /// image list; one with an image its label and 31 (181); both 25
    /// high; TB_GETBUTTONSIZE is 177 x 25.
    #[test]
    fn a_list_toolbars_button_without_an_image_keeps_no_room_for_one() {
        for images in [false, true] {
            let (ctx, mut memory, hwnd) = labelled_toolbar(8, TBSTYLE_LIST);
            let dejavu = font(&ctx, "DejaVu Sans", -16);
            if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
                eprintln!("skipping: DejaVu Sans is not in the fonts folder");
                return;
            }
            if images {
                let list = 0x00A1_0004;
                ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(list, ImageList { width: 16, height: 16, ..Default::default() });
                toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, list); // TB_SETIMAGELIST
            }
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 0);
            const PLAIN: &str = "nnnnn mm nnnnnn";
            add_buttons(&ctx, &mut memory, hwnd, &[(-2, 1, BTNS_SHOWTEXT | BTNS_AUTOSIZE, PLAIN), (0, 2, BTNS_SHOWTEXT | BTNS_AUTOSIZE, PLAIN), (-2, 3, BTNS_SHOWTEXT | BTNS_AUTOSIZE, "x")]);
            assert_eq!(with_toolbar(&ctx, hwnd, |t| t.buttons[0].label_width), 150, "DT_CALCRECT's, as on Windows");
            let (none, image, narrow) = (item_rect(&ctx, &mut memory, hwnd, 0), item_rect(&ctx, &mut memory, hwnd, 1), item_rect(&ctx, &mut memory, hwnd, 2));
            assert_eq!((none.width(), none.height()), (161, 25), "image list: {images}");
            assert_eq!((image.width(), image.height()), (181, 25), "image list: {images}");
            assert_eq!(narrow.width(), 21, "\"x\", 10 wide");
            assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (177, 25), "image list: {images}");
            // The label of the one without an image starts near its edge.
            let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
            let m = metrics(&ctx, hwnd);
            let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
            let at = |index: usize| labels[index].as_ref().unwrap().lines[0].at.0;
            assert_eq!(at(0) - none.left, EDGE + PAD.0 / 2);
            assert_eq!(at(1) - image.left, EDGE + 16 + LIST_GAP + 2);
            assert!(at(0) + 150 <= none.right && at(1) + 150 <= image.right, "the labels inside their buttons");
        }
    }

    /// #885, as Windows (LABELS and LABELS6 guests, run 50394543470,
    /// DejaVu Sans 16): a status bar draws and measures its text in the
    /// font WM_SETFONT gave it, as TextOut in comctl32 version 5 ("AVATAR
    /// To office" 136 wide) and as DrawText, kerned, in version 6 (128);
    /// it is a line and 7 high in version 5 (26) and a line and 4 in
    /// version 6 (23), 20 in the GUI face. A centred or right-aligned
    /// part is placed by that width.
    #[test]
    fn a_status_bar_draws_in_the_font_wm_setfont_gives() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (parent, hwnd) = (0x300, 0x400);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 400, height: 300, visible: true, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD, class: "msctls_statusbar32".into(), width: 400, height: 20, visible: true, ..Default::default() });
        }
        let units: Vec<u16> = "AVATAR To office".encode_utf16().collect();
        assert!(matches!(status_font(&ctx, hwnd), LabelFont::Face(_)), "the GUI face without a font");
        assert_eq!(status_height(&ctx, hwnd), STATUS_HEIGHT);
        let dejavu = font(&ctx, "DejaVu Sans", -16);
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, dejavu, 1), 0);
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), dejavu, "WM_GETFONT");
        let tabbed: Vec<u16> = "\t\t".encode_utf16().chain(units.iter().copied()).collect();
        with_status(&ctx, hwnd, |s| {
            s.parts = vec![200, -1];
            s.texts.insert(0, (units.clone(), 0));
            s.texts.insert(1, (tabbed.clone(), 0));
        });
        for (themed, width, height) in [(false, 136, 26), (true, 128, 23)] {
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let font = status_font(&ctx, hwnd);
            assert!(matches!(font, LabelFont::TrueType { handle, lines, .. } if handle == dejavu && lines == themed), "version 6: {themed}");
            assert_eq!(font.width(&ctx, &units), width, "version 6: {themed}");
            assert_eq!(status_height(&ctx, hwnd), height, "version 6: {themed}");
            status_proc(&ctx, &mut memory, hwnd, 0x0005, 0, 0);
            let placed = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.y, w.height)).unwrap();
            assert_eq!(placed.1, height, "WM_SIZE: along the parent's bottom, as high as its font needs");
            let rects = status_rects(&ctx, hwnd);
            let status = with_status(&ctx, hwnd, |s| s.clone());
            let texts = status_texts(&ctx, &status, &font, &rects);
            assert_eq!(texts[0].units, units);
            assert!(texts[0].line.is_none(), "drawn on the DC");
            assert_eq!(texts[0].at, (rects[0].left + 4, rects[0].top + 2));
            assert_eq!(texts[1].units, units, "the tabs taken off");
            assert_eq!(texts[1].at.0, rects[1].right - 4 - width, "right-aligned by its width as drawn");
        }
        // WM_SETFONT(0): the GUI face again.
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, 0, 1);
        assert!(matches!(status_font(&ctx, hwnd), LabelFont::Face(_)));
        assert_eq!(status_height(&ctx, hwnd), STATUS_HEIGHT);
    }

    /// #750: DT_WORDBREAK: words go onto a line while they fit, the
    /// last line takes the rest cut with "...", one row is the label on
    /// one line.
    #[test]
    fn a_label_wraps_at_word_breaks_onto_its_rows() {
        let ctx = ApiContext::default();
        let font = LabelFont::default();
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let text = units("Open the selected file now");
        let room = width_of(&ctx, "Open the");
        let lines = wrap_label(&ctx, &font, &text, room, 2);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], units("Open the"));
        let last = String::from_utf16_lossy(&lines[1]);
        assert!(last.starts_with("sel") && last.ends_with("..."), "{last}");
        assert!(width_of(&ctx, &last) <= room);
        let lines = wrap_label(&ctx, &font, &text, room, 9);
        assert_eq!(lines, vec![units("Open the"), units("selected"), units("file now")]);
        assert_eq!(wrap_label(&ctx, &font, &units("Go"), room, 3), vec![units("Go")]);
        assert_eq!(wrap_label(&ctx, &font, &text, 1000, 1), vec![text.clone()]);
        assert_eq!(wrap_label(&ctx, &font, &text, room, 1), vec![fit_label(&ctx, &font, &text, room)]);
    }

    /// #750: TB_SETMAXTEXTROWS(2) with TB_SETBUTTONWIDTH's limit: a
    /// label wider than the button wraps onto a second line under the
    /// image, the buttons a line taller; one row again cuts it with "...".
    #[test]
    fn more_text_rows_wrap_a_label_and_make_the_buttons_taller() {
        let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
        add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, "Open the selected file"), (1, 2, 0, "Go")]);
        let cap = PAD.0 + width_of(&ctx, "Open the selected");
        toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, (cap as u32) << 16);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (cap, 16 + PAD.1 + 1 + 13), "one line, cut");
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 2, 0), 1, "TB_SETMAXTEXTROWS");
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x43D, 0, 0), 2);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (cap, 16 + PAD.1 + 1 + 2 * 13), "two lines");
        let toolbar = with_toolbar(&ctx, hwnd, |t| t.clone());
        let m = metrics(&ctx, hwnd);
        let labels = labels(&ctx, &toolbar, &m, &rects(&ctx, hwnd));
        let first = labels[0].as_ref().unwrap();
        let texts: Vec<String> = first.lines.iter().map(|l| String::from_utf16_lossy(&l.units)).collect();
        assert_eq!(texts, ["Open the selected", "file"]);
        assert_eq!(first.lines[1].at.1, first.lines[0].at.1 + 13, "a line below");
        assert_eq!(labels[1].as_ref().unwrap().lines.len(), 1);
        // Labels that fit stay on one line: the buttons one line tall.
        toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 0xFFFF | 0xFFFF << 16);
        assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd).1, 16 + PAD.1 + 1 + 13);
    }

    /// #918: TB_HITTEST answers a button's index, a negative for a
    /// separator and off the buttons, the count above them: every line
    /// tabs917 printed on Windows (Server 2022 and 2025, comctl32
    /// version 5, run 50482346371) for ten toolbars, from Windows' own
    /// TB_GETITEMRECTs, the row just under a TBSTYLE_FLAT toolbar's
    /// buttons too, where Windows answers the count once more (#971).
    #[test]
    fn tb_hittest_answers_as_windows_does() {
        const ORACLE: &str = include_str!("testdata/tabs917-windows.txt");
        // (separator, hidden) of each toolbar's buttons, by its name.
        let plain = (false, false);
        let (sep, hidden) = ((true, false), (false, true));
        let toolbars: [(&str, &[(bool, bool)]); 10] = [
            ("two buttons", &[plain, plain]),
            ("two buttons, TBSTYLE_FLAT", &[plain, plain]),
            ("two buttons, TBSTYLE_LIST", &[plain, plain]),
            ("a button, a separator 8 wide, two buttons", &[plain, sep, plain, plain]),
            ("a button, a hidden one, a button", &[plain, hidden, plain]),
            ("a button, a disabled one, a button", &[plain, plain, plain]),
            ("a button, one with TBSTATE_WRAP, two buttons", &[plain, plain, plain, plain]),
            ("separator, button, two separators, button, separator", &[sep, plain, sep, sep, plain, sep]),
            ("one button", &[plain]),
            ("no buttons", &[]),
        ];
        let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("  a toolbar 300 x 60")).skip(1).peekable();
        let mut checked = 0;
        for (name, kinds) in toolbars {
            let head = lines.next().unwrap().trim_start();
            let rest = head.strip_prefix(name).and_then(|r| r.strip_prefix("; TB_GETITEMRECT")).unwrap_or_else(|| panic!("{name}: {head}"));
            // " 0:0,2..23,24 1:23,2..46,24"; a hidden button's has "(0)".
            let rects: Vec<Rect> = rest
                .split_whitespace()
                .map(|part| {
                    let numbers: Vec<i32> = part.split_once(':').unwrap().1.trim_end_matches("(0)").split([',', '.']).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
                    Rect::new(numbers[0], numbers[1], numbers[2], numbers[3])
                })
                .collect();
            assert_eq!(rects.len(), kinds.len(), "{name}");
            while let Some(line) = lines.peek().copied().and_then(|l| l.trim_start().strip_prefix("TB_HITTEST along x at y ")) {
                lines.next();
                let (y, windows) = line.split_once(':').unwrap();
                let y: i32 = y.parse().unwrap();
                let mut ours = String::new();
                let mut last = i32::MIN;
                for x in -3..303 {
                    let hit = hit_test(&rects, kinds, name.ends_with("TBSTYLE_FLAT"), x, y);
                    if hit != last {
                        ours += &format!(" {x}:{hit}");
                        last = hit;
                    }
                }
                assert_eq!(ours, windows, "{name}, y {y}");
                checked += 1;
            }
        }
        assert_eq!(checked, 10 * 11);
    }

    /// #918: the message itself, as the MIRROR guest sends it (Windows:
    /// "TB_HITTEST 5 inside button 0: 0; 30 past button 1: -3").
    #[test]
    fn tb_hittest_reads_its_point_and_answers_past_the_last_button() {
        for ptr in [4, 8] {
            let (ctx, mut memory, hwnd) = labelled_toolbar(ptr, 0);
            add_buttons(&ctx, &mut memory, hwnd, &[(0, 800, 0, ""), (1, 801, 0, "")]);
            let (first, second) = (item_rect(&ctx, &mut memory, hwnd, 0), item_rect(&ctx, &mut memory, hwnd, 1));
            let mut hit = |x: i32, y: i32| {
                let _ = memory.write_u32(0x2_9000, x as u32);
                let _ = memory.write_u32(0x2_9004, y as u32);
                toolbar_proc(&ctx, &mut memory, hwnd, 0x445, 0, 0x2_9000) as i32
            };
            assert_eq!(hit(first.left + 5, first.top + 8), 0, "{ptr}");
            assert_eq!(hit(second.left + 5, second.top + 8), 1, "{ptr}");
            assert_eq!(hit(second.right + 30, first.top + 8), -3, "{ptr}");
            assert_eq!(hit(-1, first.top + 8), -3, "{ptr}");
        }
    }

    // ── #985: the bars' own font; a toolbar's top margin ─────────────

    /// Whether "Segoe UI" is Selawik here (the fonts folder).
    fn has_selawik(ctx: &ApiContext, handle: u32) -> bool {
        crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).is_some_and(|f| f.face.win_family == "Selawik")
    }

    /// A toolbar made as the MIRROR guest's "leftovers" makes it (#985):
    /// a child 300 x 28 of a window, CCS_NOPARENTALIGN | CCS_NORESIZE and
    /// `style`, through WM_NCCREATE and WM_CREATE, TB_SETBITMAPSIZE 0 x 0
    /// (with `font` given first, 0: none), buttons "First" and "Second"
    /// (I_IMAGENONE, BTNS_AUTOSIZE). Their rectangles and WM_GETFONT.
    fn leftover_toolbar(style: u32, font: impl Fn(&ApiContext) -> u32) -> (Option<(Rect, Rect)>, u32, u32) {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let hwnd = 0x700;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, width: 420, height: 340, visible: true, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow {
                hwnd,
                parent: 0x300,
                class: "ToolbarWindow32".into(),
                style: user::WS_CHILD | CCS_NOPARENTALIGN | CCS_NORESIZE | style,
                width: 300,
                height: 28,
                visible: true,
                ..Default::default()
            });
        }
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
        let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
        let got = toolbar_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0);
        let given = font(&ctx);
        if given != 0 {
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, given, 0);
        }
        toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 0); // TB_SETBITMAPSIZE 0 x 0
        add_buttons(&ctx, &mut memory, hwnd, &[(I_IMAGENONE, 1, BTNS_AUTOSIZE, "First"), (I_IMAGENONE, 2, BTNS_AUTOSIZE, "Second")]);
        let rects = has_selawik(&ctx, segoe).then(|| (item_rect(&ctx, &mut memory, hwnd, 0), item_rect(&ctx, &mut memory, hwnd, 1)));
        (rects, got, segoe)
    }

    /// #985: a toolbar has a font before WM_SETFONT, Segoe UI 9, which
    /// WM_GETFONT answers and its labels are measured in; its rows of
    /// buttons start 2 down, a TBSTYLE_FLAT one's at 0, CCS_NODIVIDER or
    /// not. Windows Server 2022 and 2025, comctl32 version 5: the MIRROR
    /// guest's "leftovers" (runs 50496433591, 50497192720: "the
    /// toolbar's TB_GETITEMRECT 0: 0 2 33 23") and
    /// `scripts/windows-oracle/bars985.c` (run 50504366329: WM_GETFONT
    /// "Segoe UI" -12, lines of 15, "First" 22 and "Second" 39 wide;
    /// "TBSTYLE_LIST | CCS_NODIVIDER, bitmaps 0 x 0, no images" 0,2..33,23
    /// 33,2..83,23; with TBSTYLE_FLAT 0,0..33,21; in DEFAULT_GUI_FONT
    /// 0,2..30,21 30,2..78,21).
    #[test]
    fn a_toolbar_is_in_segoe_ui_9_and_its_buttons_are_2_down() {
        let none = |_: &ApiContext| 0;
        let (rects, got, segoe) = leftover_toolbar(TBSTYLE_LIST | CCS_NODIVIDER, none);
        assert!(segoe != 0 && got == segoe, "WM_GETFONT: the bars' font");
        let Some(rects) = rects else {
            eprintln!("skipping: Segoe UI is not Selawik here");
            return;
        };
        // Windows' Segoe UI has lines of 15, OTW's stand-in Selawik of
        // 16 (as Windows has Selawik: fontadv-windows.txt, "h -12 tm 16"):
        // the buttons are a line and 6 high, 21 there, 22 here; their
        // widths are the same.
        let line = {
            let ctx = ApiContext::default();
            let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
            LabelFont::of(&ctx, segoe).height()
        };
        assert_eq!(line, 16, "Selawik -12");
        let h = line + 6;
        assert_eq!(rects, (Rect::new(0, 2, 33, 2 + h), Rect::new(33, 2, 83, 2 + h)));
        assert_eq!(leftover_toolbar(TBSTYLE_LIST | CCS_NODIVIDER | TBSTYLE_FLAT, none).0, Some((Rect::new(0, 0, 33, h), Rect::new(33, 0, 83, h))), "flat");
        let gui = |ctx: &ApiContext| font(ctx, "MS Shell Dlg", -11);
        assert_eq!(leftover_toolbar(TBSTYLE_LIST | CCS_NODIVIDER, gui).0, Some((Rect::new(0, 2, 30, 21), Rect::new(30, 2, 78, 21))), "DEFAULT_GUI_FONT");
        assert_eq!((top_margin(CCS_NODIVIDER), top_margin(CCS_NODIVIDER | TBSTYLE_FLAT), top_margin(0), top_margin(TBSTYLE_FLAT)), (2, 0, 2, 0), "in the client area, the divider above it (#1027)");
    }

    /// #985: a status bar's own font is Segoe UI 9 too, and in it the bar
    /// is a line of 15 and 7 high: 22, with or without SBARS_SIZEGRIP.
    /// Windows Server 2022 and 2025, comctl32 version 5 (the MIRROR
    /// guest's "leftovers", run 50497192720: "a status bar with
    /// SBARS_SIZEGRIP: ... 22 high"; bars985.c, run 50504366329: 22 in a
    /// WS_OVERLAPPEDWINDOW and in a WS_POPUP, 20 in DEFAULT_GUI_FONT).
    #[test]
    fn a_status_bar_is_in_segoe_ui_9_and_22_high() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (parent, hwnd) = (0x300, 0x400);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, width: 404, height: 301, visible: true, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD | SBARS_SIZEGRIP, class: "msctls_statusbar32".into(), title: "Ready".into(), visible: true, ..Default::default() });
        }
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0), 0);
        let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
        assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), segoe, "WM_GETFONT");
        if !has_selawik(&ctx, segoe) {
            eprintln!("skipping: Segoe UI is not Selawik here");
            return;
        }
        // A line and 7: Windows' Segoe UI's 15 make 22, OTW's Selawik's
        // 16 (Windows' too) 23.
        let line = LabelFont::of(&ctx, segoe).height();
        assert_eq!(line, 16, "Selawik -12");
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(|w| (w.y, w.width, w.height)), Some((301 - (line + 7), 404, line + 7)));
        status_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, font(&ctx, "MS Shell Dlg", -11), 1);
        assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(|w| w.height), Some(20), "DEFAULT_GUI_FONT");
    }

    // ── #1008: what else bars985.c found ─────────────────────────────

    /// A toolbar as `scripts/windows-oracle/bars985.c` makes it: a child
    /// 300 x 40 at 10,150 (CCS_NOPARENTALIGN | CCS_NORESIZE and `style`),
    /// WM_NCCREATE and WM_CREATE, `font` given (0: none), TB_SETBITMAPSIZE
    /// 0 x 0 if `bitmap0`, the standard small images if `standard`, and
    /// "First", "Second" (BTNS_AUTOSIZE) and "Ab" (not). Its client height,
    /// TB_GETBUTTONSIZE and the three TB_GETITEMRECTs.
    fn bars985_toolbar(style: u32, bitmap0: bool, font: impl Fn(&ApiContext) -> u32, standard: bool) -> (i32, (i32, i32), Vec<Rect>) {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let hwnd = 0x700;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, width: 420, height: 340, visible: true, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow {
                hwnd,
                parent: 0x300,
                class: "ToolbarWindow32".into(),
                style: user::WS_CHILD | CCS_NOPARENTALIGN | CCS_NORESIZE | style,
                x: 10,
                y: 150,
                width: 300,
                height: 40,
                visible: true,
                ..Default::default()
            });
        }
        toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
        toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
        let given = font(&ctx);
        if given != 0 {
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, given, 0);
        }
        if bitmap0 {
            toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 0);
        }
        if standard {
            // HINST_COMMCTRL, IDB_STD_SMALL_COLOR
            for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                memory.write_u32(at, value).unwrap();
            }
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000), 0, "TB_ADDBITMAP");
        }
        let image = |i: i32| if standard { i } else { I_IMAGENONE };
        add_buttons(&ctx, &mut memory, hwnd, &[(image(0), 1, BTNS_AUTOSIZE, "First"), (image(1), 2, BTNS_AUTOSIZE, "Second"), (image(2), 3, 0, "Ab")]);
        let rects = (0..3).map(|i| item_rect(&ctx, &mut memory, hwnd, i)).collect();
        (client(&ctx, hwnd).1, size_of_buttons(&ctx, &mut memory, hwnd), rects)
    }

    /// #1008: a toolbar's buttons as Windows Server 2022 and 2025 size
    /// them, comctl32 version 5 (`scripts/windows-oracle/bars985.c`, run
    /// 50504366329, kept as `testdata/bars985-windows.txt`), every
    /// toolbar of that run replayed. In the bar's own font, Segoe UI 9,
    /// Windows' lines are 15 high and OTW's Selawik's 16 (as Windows'
    /// Selawik's), so there the heights are 1 more; in DEFAULT_GUI_FONT
    /// they are Windows' own.
    #[test]
    fn a_toolbars_buttons_are_as_windows_sizes_them() {
        const ORACLE: &str = include_str!("testdata/bars985-windows.txt");
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
        let mut checked = 0;
        let mut failed = Vec::new();
        for line in ORACLE.lines().filter_map(|l| l.strip_prefix("  toolbar, ")) {
            let (name, rest) = line.split_once(": window ").unwrap();
            let gui = name.ends_with("DEFAULT_GUI_FONT");
            let style = [("TBSTYLE_LIST", TBSTYLE_LIST), ("TBSTYLE_FLAT", TBSTYLE_FLAT), ("CCS_NODIVIDER", CCS_NODIVIDER)].iter().filter(|(n, _)| name.split(", ").next().unwrap().split(" | ").any(|p| p == *n)).fold(0, |s, (_, v)| s | v);
            let shell = |ctx: &ApiContext| if gui { font(ctx, "MS Shell Dlg", -11) } else { 0 };
            let (client_height, size, rects) = bars985_toolbar(style, name.contains("bitmaps 0 x 0"), shell, name.contains("standard images"));
            // (A TBSTYLE_LIST button's height is the larger of the line
            // and the image, 16: the same in both fonts.)
            let taller = if gui || (style & TBSTYLE_LIST != 0 && !name.contains("bitmaps 0 x 0")) {
                0
            } else {
                let ctx = ApiContext::default();
                let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
                if !has_selawik(&ctx, segoe) {
                    eprintln!("skipping {name}: Segoe UI is not Selawik here");
                    continue;
                }
                LabelFont::of(&ctx, segoe).height() - 15
            };
            let (head, items) = rest.split_once("; TB_GETITEMRECT").unwrap();
            let w = numbers(head);
            // 10,150..310,190 client 300 x 40; TB_GETBUTTONSIZE 51 x 21; TB_GETPADDING 7,6
            // (Without CCS_NODIVIDER the divider is non-client, #1027.)
            let mut bad = Vec::new();
            if client_height != w[5] { bad.push(format!("client {client_height} want {}", w[5])); }
            if size != (w[6], w[7] + taller) { bad.push(format!("size {size:?} want {:?}", (w[6], w[7] + taller))); }
            let windows: Vec<Rect> = items.split_whitespace().map(|item| {
                let n = numbers(item.split_once(':').unwrap().1);
                Rect::new(n[0], n[1], n[2], n[3] + taller)
            }).collect();
            if rects != windows { bad.push(format!("rects {rects:?} want {windows:?}")); }
            if !bad.is_empty() { failed.push(format!("{name}: {}", bad.join("; "))); }
            checked += 1;
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
        assert!(checked >= 3, "{checked}");
    }

    /// #1008: a toolbar's bitmap size and the buttons' size it makes, step
    /// by step, as Windows Server 2022 and 2025 have them, comctl32
    /// version 5 (`scripts/windows-oracle/bars1008.c`, run 50509578644,
    /// kept as `testdata/bars1008-windows.txt`; both images the same):
    /// the bitmaps are 16 x 16 until told otherwise (the standard small
    /// images too), a side of 0 is 1, TB_SETBITMAPSIZE without labels
    /// makes the buttons the images and 7, 6. Labels in Segoe UI 9: a line
    /// of 15 there, Selawik's 16 here, so a line under the image is 1
    /// higher here, and a TBSTYLE_LIST button by as much as the line
    /// passes the image. A TBSTYLE_LIST toolbar is 27 wide as made, the
    /// image and 27 after TB_SETBITMAPSIZE (#1028).
    #[test]
    fn a_toolbars_bitmap_size_sizes_its_buttons_as_on_windows() {
        const ORACLE: &str = include_str!("testdata/bars1008-windows.txt");
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
        let ctx = ApiContext::default();
        let segoe = crate::win32::controls::command_link_fonts(&ctx).1;
        if !has_selawik(&ctx, segoe) {
            eprintln!("skipping: Segoe UI is not Selawik here");
            return;
        }
        let line = LabelFont::of(&ctx, segoe).height();
        let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("toolbars")).skip(1).peekable();
        let mut failed = Vec::new();
        let mut checked = 0;
        while let Some(name) = lines.next_if(|l| l.starts_with("  toolbar, ")).map(|l| l.trim_start_matches("  toolbar, ")) {
            let list = name.starts_with("TBSTYLE_LIST");
            let labels = !name.contains("no labels");
            let standard = name.contains("standard images");
            let set = name.split_once("bitmaps ").map(|(_, size)| {
                let n = numbers(size);
                (n[0], n[1])
            });
            let bitmap = set.map_or((16, 16), |(w, h)| (w.max(1), h.max(1)));
            // How much higher OTW's buttons are for its line of 16.
            let taller = match (labels, list) {
                (false, _) => 0,
                (true, false) => line - 15,
                (true, true) => bitmap.1.max(line) - bitmap.1.max(15),
            };
            let (c, mut memory, hwnd) = labelled_toolbar(8, if list { TBSTYLE_LIST } else { 0 });
            let ctx = c;
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
            let mut steps = Vec::new();
            steps.push(("made", size_of_buttons(&ctx, &mut memory, hwnd)));
            let lparam = |(w, h): (i32, i32)| w as u32 | (h as u32) << 16;
            if let Some(size) = set {
                toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, lparam(size));
                steps.push(("after TB_SETBITMAPSIZE", size_of_buttons(&ctx, &mut memory, hwnd)));
            }
            if standard {
                for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                    memory.write_u32(at, value).unwrap();
                }
                toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
                steps.push(("after TB_ADDBITMAP IDB_STD_SMALL_COLOR", size_of_buttons(&ctx, &mut memory, hwnd)));
            }
            let image = |i: i32| if standard { i } else { I_IMAGENONE };
            let texts = if labels { ["First", "Second", "Ab"] } else { [""; 3] };
            add_buttons(&ctx, &mut memory, hwnd, &[(image(0), 1, 0, texts[0]), (image(1), 2, 0, texts[1]), (image(2), 3, 0, texts[2])]);
            steps.push(("after the buttons", size_of_buttons(&ctx, &mut memory, hwnd)));
            if let Some(size) = set {
                toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, lparam(size));
                steps.push(("after TB_SETBITMAPSIZE again", size_of_buttons(&ctx, &mut memory, hwnd)));
            }
            let labelled_yet = |step: &str| labels && (step.starts_with("after the buttons") || step.ends_with("again"));
            for (step, ours) in steps {
                let windows = lines.next().unwrap();
                assert!(windows.trim_start().starts_with(step), "{name}: {step} / {windows}");
                let n = numbers(windows.rsplit_once("TB_GETBUTTONSIZE").unwrap().1);
                let want = (n[0], n[1] + if labelled_yet(step) { taller } else { 0 });
                if ours != want {
                    failed.push(format!("{name}, {step}: {ours:?}, Windows {want:?}"));
                }
                checked += 1;
            }
            let windows = numbers(lines.next().unwrap().trim_start().strip_prefix("button 2:").unwrap());
            let ours = item_rect(&ctx, &mut memory, hwnd, 2);
            let want = Rect::new(windows[0], windows[1], windows[2], windows[3] + taller);
            if ours != want {
                failed.push(format!("{name}, button 2: {ours:?}, Windows {want:?}"));
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
        assert!(checked >= 30, "{checked}");
    }

    /// #1027: a toolbar's divider is outside its client area, replayed
    /// from Windows Server 2025, comctl32 version 5
    /// (`scripts/windows-oracle/nc1018.c`, run 50516485587, kept as
    /// `testdata/nc1018-windows.txt`; Server 2022 the same): after
    /// TB_AUTOSIZE a toolbar of three unlabelled buttons with the standard
    /// images has a client area of its rows and 4, starting 2 down
    /// without CCS_NODIVIDER (3 with WS_BORDER), its buttons 2 down in it
    /// (a flat one's at its top); one of a size given keeps it, the
    /// divider taken from its client area. (Where a parent-aligned
    /// WS_BORDER or CCS_BOTTOM toolbar goes is not compared.)
    #[test]
    fn a_toolbars_divider_is_outside_its_client_area_as_on_windows() {
        const ORACLE: &str = include_str!("testdata/nc1018-windows.txt");
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
        let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("divider")).skip(1).peekable();
        let mut checked = 0;
        let mut failed = Vec::new();
        while let Some(name) = lines.next_if(|l| l.starts_with("  toolbar, ")).map(|l| l.trim_start_matches("  toolbar, ").split_once(": style").unwrap().0) {
            let mut rows = Vec::new();
            while let Some(line) = lines.next_if(|l| l.starts_with("   ")) {
                rows.push(line);
            }
            if name.contains("labels") {
                continue;
            }
            let sized = name.contains("CCS_NORESIZE");
            let style = [("TBSTYLE_FLAT", TBSTYLE_FLAT), ("CCS_NODIVIDER", CCS_NODIVIDER), ("WS_BORDER", user::WS_BORDER), ("CCS_BOTTOM", 0x3)]
                .iter()
                .filter(|(n, _)| name.split(", ").next().unwrap().split(" | ").any(|p| p == *n))
                .fold(if sized { CCS_NOPARENTALIGN | CCS_NORESIZE } else { 0 }, |s, (_, v)| s | v);
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(8);
            let hwnd = 0x700;
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, width: 404, height: 301, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent: 0x300, class: "ToolbarWindow32".into(), style: user::WS_CHILD | user::WS_VISIBLE | style, x: 10, y: 150, width: 300, height: 40, visible: true, ..Default::default() });
            }
            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
            for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                memory.write_u32(at, value).unwrap();
            }
            toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
            add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, ""), (1, 2, 0, ""), (2, 3, 0, "")]);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x421, 0, 0);
            let at = rows.iter().position(|r| r.contains("TB_AUTOSIZE")).unwrap();
            // window 0,0..404,28 client 404 x 26 at 0,2; TB_GETBUTTONSIZE 23 x 22; button 0 0,2..23,24; ...
            let w = numbers(rows[at + 1].split_once("; WM_NCCALCSIZE").unwrap().0);
            let window = ctx.shared.borrow().gui.window(hwnd).unwrap().clone();
            let (l, t, r, b) = user::nc_insets(&window);
            let button = item_rect(&ctx, &mut memory, hwnd, 0);
            let placed = name.contains("WS_BORDER") || name.contains("CCS_BOTTOM");
            // (A WS_BORDER toolbar is 2 wider on Windows, its border
            // outside its parent.)
            let ours = (if placed { w[4] } else { window.width - l - r }, window.height - t - b, l, t, button);
            let want = (w[4], w[5], w[6], w[7], Rect::new(w[11], w[12], w[13], w[14]));
            if ours != want {
                failed.push(format!("{name}: client {ours:?}, Windows {want:?}"));
            }
            if !placed && (window.width, window.height) != (w[2] - w[0], w[3] - w[1]) {
                failed.push(format!("{name}: window {} x {}, Windows {} x {}", window.width, window.height, w[2] - w[0], w[3] - w[1]));
            }
            checked += 1;
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
        assert!(checked >= 7, "{checked}");
    }

    /// #1027: the divider is drawn above the client area: a line in
    /// COLOR_3DSHADOW, one in COLOR_3DHILIGHT, then the client area
    /// (Windows' screen down a toolbar, nc1018.c, run 50516485587: rows
    /// "0 shadow 1 hilight 2 face"); CCS_NODIVIDER taken away by
    /// TB_SETSTYLE moves the client area down 2.
    #[test]
    fn a_toolbars_divider_is_drawn_above_its_client_area() {
        let (ctx, mut program) = hot_toolbar(4, 0, &HOT_BUTTONS);
        let before = program.rect_of(&ctx, 0);
        let style = style_of(&ctx, TB_HWND);
        program.send(&ctx, 0x438, 0, style & 0xFFFF & !CCS_NODIVIDER);
        let window = ctx.shared.borrow().gui.window(TB_HWND).unwrap().clone();
        assert_eq!(user::nc_insets(&window), (0, 2, 0, 0));
        assert_eq!(client(&ctx, TB_HWND), (600, 38));
        assert_eq!(program.rect_of(&ctx, 0), before, "the same place in the client area");
        let s = program.paint(&ctx);
        assert_eq!((pixel(&s, 590, 0), pixel(&s, 590, 1), pixel(&s, 590, 2)), (sys_color(16), sys_color(20), sys_color(15)));
        program.send(&ctx, 0x438, 0, style & 0xFFFF);
        let window = ctx.shared.borrow().gui.window(TB_HWND).unwrap().clone();
        assert_eq!(user::nc_insets(&window), (0, 0, 0, 0), "CCS_NODIVIDER again");
    }

    /// #1028: a toolbar's TB_GETBUTTONSIZE step by step before and after
    /// it has labels, replayed from Windows Server 2025, comctl32 version 5
    /// (`scripts/windows-oracle/nc1018.c`, run 50516485587, kept as
    /// `testdata/nc1018-windows.txt`; Server 2022 the same): a TBSTYLE_LIST
    /// toolbar starts 27 x 22; TB_SETBITMAPSIZE of a new size makes the
    /// buttons the images and 7 across (a TBSTYLE_LIST toolbar's the old
    /// images' width and 4 more), labels or none, and as high as the
    /// labels and images make them; WM_SETFONT, TB_SETMAXTEXTROWS,
    /// TB_SETBUTTONWIDTH, TB_SETEXTENDEDSTYLE and TB_ADDSTRING measure a
    /// TBSTYLE_LIST toolbar without labels as if its label were as wide as
    /// the images. Labels are in Segoe UI 9 there and Selawik here (a line
    /// of 15 and 16), so what a label's width makes is left to #1008's
    /// tests and the heights are taken 1 higher where labels show.
    #[test]
    fn a_toolbars_buttons_size_before_and_after_labels_as_on_windows() {
        const ORACLE: &str = include_str!("testdata/nc1018-windows.txt");
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
        let segoe = crate::win32::controls::command_link_fonts(&ApiContext::default()).1;
        let line = {
            let ctx = ApiContext::default();
            if !has_selawik(&ctx, segoe) {
                eprintln!("skipping: Segoe UI is not Selawik here");
                return;
            }
            LabelFont::of(&ctx, segoe).height()
        };
        let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("list")).peekable();
        let mut failed = Vec::new();
        let mut checked = 0;
        while let Some(section) = lines.next() {
            assert!(section.starts_with("list"), "{section}");
            while let Some(name) = lines.next_if(|l| l.starts_with("  ")).map(|l| l.trim_start()) {
                let list = name.starts_with("TBSTYLE_LIST") && !name.contains("added by");
                let (c, mut memory, hwnd) = labelled_toolbar(8, if list { TBSTYLE_LIST } else { 0 } | if name.contains("TBSTYLE_FLAT") { TBSTYLE_FLAT } else { 0 });
                let ctx = c;
                toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
                toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
                let gui = font(&ctx, "MS Shell Dlg", -11);
                let arial = font(&ctx, "Arial", -30);
                let mut labels = false;
                let mut strings = false;
                let mut gui_font = false;
                let mut bitmap_height = 16;
                while let Some(step) = lines.next_if(|l| l.starts_with("    ")).map(|l| l.trim_start()) {
                    if let Some((index, rect)) = step.strip_prefix("button 1:").map(|r| (1, r)).or_else(|| step.strip_prefix("button 0:").map(|r| (0, r))) {
                        let n = numbers(rect);
                        let ours = item_rect(&ctx, &mut memory, hwnd, index);
                        if !labels && ours != Rect::new(n[0], n[1], n[2], n[3]) {
                            failed.push(format!("{name}, {step}: {ours:?}"));
                        }
                        continue;
                    }
                    let (when, size) = step.split_once(": TB_GETBUTTONSIZE ").unwrap();
                    let set_size = when.strip_prefix("after TB_SETBITMAPSIZE ").map(numbers);
                    match when {
                        "made" => {}
                        _ if set_size.is_some() => {
                            let n = set_size.as_ref().unwrap();
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, n[0] as u32 | (n[1] as u32) << 16);
                        }
                        "after WM_SETFONT" => {
                            gui_font = !name.contains("Arial");
                            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, if gui_font { gui } else { arial }, 0);
                        }
                        "after TB_SETPADDING" => {
                            let n = numbers(name.split_once("TB_SETPADDING ").unwrap().1);
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x457, 0, n[0] as u32 | (n[1] as u32) << 16);
                        }
                        "after TB_SETBUTTONSIZE 30 x 28" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 30 | 28 << 16);
                        }
                        "after two buttons" => {
                            add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, BTNS_AUTOSIZE, ""), (1, 2, 0, "")]);
                        }
                        "after a button" => {
                            add_buttons(&ctx, &mut memory, hwnd, &[(2, 3, 0, "")]);
                        }
                        "after TB_SETIMAGELIST 0" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, 0);
                        }
                        "after it" if name.ends_with("TB_SETMAXTEXTROWS 0") => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0);
                        }
                        "after it" if name.ends_with("WM_SETFONT") => {
                            gui_font = true;
                            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, gui, 0);
                        }
                        "after it" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 0);
                        }
                        "after TB_SETBUTTONSIZE" => {
                            let n = name.split_once("TB_SETBUTTONSIZE ").map(|(_, size)| numbers(size)).unwrap();
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, n[0] as u32 | (n[1] as u32) << 16);
                        }
                        "after TB_SETBUTTONWIDTH" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 60 | 80 << 16);
                        }
                        "after TB_SETBUTTONWIDTH 0..0" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x43B, 0, 0);
                        }
                        "after TB_SETSTYLE" | "after SetWindowLong" => {
                            let style = style_of(&ctx, hwnd) ^ TBSTYLE_LIST;
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x438, 0, style & 0xFFFF);
                        }
                        "after TB_SETEXTENDEDSTYLE" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x454, 0, TBSTYLE_EX_MIXEDBUTTONS);
                        }
                        "after TB_SETMAXTEXTROWS" | "after TB_SETMAXTEXTROWS 0" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0);
                        }
                        "after TB_SETMAXTEXTROWS 1" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 1, 0);
                        }
                        "after TB_ADDBITMAP" | "after the standard images and buttons" => {
                            for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                                memory.write_u32(at, value).unwrap();
                            }
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
                            if when != "after TB_ADDBITMAP" {
                                add_buttons(&ctx, &mut memory, hwnd, &[(0, 1, 0, ""), (1, 2, 0, ""), (2, 3, 0, "")]);
                            }
                        }
                        "after the buttons" | "after labelled buttons" => {
                            labels = when == "after labelled buttons" || name.contains("then labelled buttons");
                            let std = name.contains("with the standard images");
                            let image = |i: i32| if std { i } else { I_IMAGENONE };
                            let texts = if labels { ["First", "Second", "Ab"] } else { [""; 3] };
                            if std {
                                for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                                    memory.write_u32(at, value).unwrap();
                                }
                                toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
                            }
                            add_buttons(&ctx, &mut memory, hwnd, &[(image(0), 1, 0, texts[0]), (image(1), 2, 0, texts[1]), (image(2), 3, 0, texts[2])]);
                        }
                        "after TB_ADDSTRING" => {
                            strings = true;
                            let _ = memory.write_bytes(0x2_1000, b"First\0Second\0\0");
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x41C, 0, 0x2_1000);
                        }
                        other => panic!("{name}: {other}"),
                    }
                    let ours = size_of_buttons(&ctx, &mut memory, hwnd);
                    if let Some(n) = &set_size {
                        bitmap_height = n[1].max(1);
                    }
                    let n = numbers(size);
                    let mut want = (n[0], n[1]);
                    if labels || strings {
                        // A label's width is the font's: only what the
                        // images make across is compared; a line is 16
                        // here, 15 there.
                        if labels && set_size.is_none() {
                            continue;
                        }
                        if !gui_font {
                            want.1 += if style_of(&ctx, hwnd) & TBSTYLE_LIST != 0 { bitmap_height.max(line) - bitmap_height.max(15) } else { line - 15 };
                        }
                    }
                    if ours != want {
                        failed.push(format!("{name}, {when}: {ours:?}, Windows {want:?}"));
                    }
                    checked += 1;
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
        assert!(checked >= 80, "{checked}");
    }

    /// #1040: TB_SETPADDING, TB_SETIMAGELIST (a list of another size,
    /// none), the standard images after TB_SETBITMAPSIZE and where the
    /// first row of buttons is, replayed from Windows Server 2025,
    /// comctl32 versions 5 and 6 (`scripts/windows-oracle/tb1040.c`, run
    /// 50547136013, kept as `testdata/tb1040-windows.txt` and
    /// `tb1040v6-windows.txt`; Server 2022 the same). Compared at each
    /// step: TB_GETBUTTONSIZE, TB_GETPADDING and the buttons' rectangles.
    /// Labels are in Segoe UI 9 there and OTW's face here: a labelled
    /// toolbar with a padding is compared by how far its sizes are from
    /// the same toolbar's with 7 x 6 (Windows' and ours), elsewhere a
    /// label's width is left out and a line taken as OTW's. Left out: what
    /// BTNS_AUTOSIZE buttons keep across TB_SETIMAGELIST (Windows keeps
    /// the width they were given) and version 6's widths after WM_SETFONT.
    #[test]
    fn a_toolbar_pads_and_sizes_its_buttons_by_its_images_as_windows() {
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
        // A step's line: (TB_GETBUTTONSIZE, TB_GETPADDING, rectangles).
        type Seen = ((i32, i32), (i32, i32), Vec<Rect>);
        let parse = |rest: &str| -> Seen {
            let mut parts = rest.split("; ");
            let n = numbers(parts.next().unwrap());
            let rects = parts.map(|p| numbers(p)).map(|n| Rect::new(n[1], n[2], n[3], n[4])).collect();
            ((n[0], n[1]), (n[2], n[3]), rects)
        };
        let mut checked = 0;
        for (oracle, v6) in [(include_str!("testdata/tb1040-windows.txt"), false), (include_str!("testdata/tb1040v6-windows.txt"), true)] {
            // (section, case, steps)
            let mut cases: Vec<(&str, &str, Vec<&str>)> = Vec::new();
            let mut section = "";
            for line in oracle.lines().skip(1) {
                if let Some(step) = line.strip_prefix("    ") {
                    cases.last_mut().unwrap().2.push(step);
                } else if let Some(name) = line.strip_prefix("  ") {
                    cases.push((section, name, Vec::new()));
                } else {
                    section = line;
                }
            }
            assert_eq!(cases.len(), 50 + 8 + 4 + 8 + 12, "v6 {v6}");
            // Each case run here: what each step showed, and Windows'.
            let run = |section: &str, name: &str, steps: &[&str]| -> Vec<(String, Seen, Seen, bool)> {
                let list = name.starts_with("TBSTYLE_LIST");
                let style = if section == "1040 tops" {
                    let mut style = 0;
                    for (flag, value) in [("TBSTYLE_FLAT", TBSTYLE_FLAT), ("TBSTYLE_LIST", TBSTYLE_LIST), ("TBSTYLE_TRANSPARENT", TBSTYLE_TRANSPARENT), ("TBSTYLE_WRAPABLE", 0x200)] {
                        if name.split(", ").next().unwrap().contains(flag) {
                            style |= value;
                        }
                    }
                    style
                } else if list {
                    TBSTYLE_LIST
                } else {
                    0
                };
                let (ctx, mut memory, hwnd) = labelled_toolbar(8, style);
                ctx.shared.borrow_mut().uxtheme.themed = v6;
                toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
                toolbar_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
                let images = |size: i32| {
                    let handle = new_image_list(&ctx, size, size);
                    let blank = IconImage { width: size, height: size, pixels: vec![None; (size * size) as usize] };
                    ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&handle).unwrap().push(vec![blank; 3]);
                    handle
                };
                let (big, small) = (images(24), images(16));
                let labels = name.contains("then labelled") || name.contains(", labels");
                let autosize = name.contains("BTNS_AUTOSIZE");
                let add = |memory: &mut crate::win32::nt6::testing::Sparse, std: u8, labels: bool, autosize: bool| {
                    if std == 1 {
                        for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                            memory.write_u32(at, value).unwrap();
                        }
                        toolbar_proc(&ctx, memory, hwnd, 0x413, 0, 0x2_6000);
                    }
                    let texts = if labels { ["First", "Second", "Ab"] } else { [""; 3] };
                    let style = if autosize { BTNS_AUTOSIZE } else { 0 };
                    let image = |i: i32| if std > 0 { i } else { I_IMAGENONE };
                    add_buttons(&ctx, memory, hwnd, &[(image(0), 1, style, texts[0]), (image(1), 2, style, texts[1]), (image(2), 3, style, texts[2])]);
                };
                let mut out = Vec::new();
                for step in steps {
                    if let Some(answer) = step.strip_prefix("TB_SETPADDING -> ") {
                        let n = numbers(name.split_once("TB_SETPADDING ").unwrap().1);
                        let side = |n: i32| if n < 0 { 0xFFFF } else { n as u32 };
                        let old = toolbar_proc(&ctx, &mut memory, hwnd, 0x457, 0, side(n[0]) | side(n[1]) << 16);
                        let w = numbers(answer);
                        assert_eq!((old & 0xFFFF, old >> 16), (w[0] as u32, w[1] as u32), "v6 {v6}, {name}");
                        continue;
                    }
                    if let Some(answer) = step.strip_prefix("TB_ADDBITMAP -> ") {
                        for (at, value) in [(0x2_6000, u32::MAX), (0x2_6004, u32::MAX), (0x2_6008, 0), (0x2_600C, 0)] {
                            memory.write_u32(at, value).unwrap();
                        }
                        let first = toolbar_proc(&ctx, &mut memory, hwnd, 0x413, 15, 0x2_6000);
                        let list = toolbar_proc(&ctx, &mut memory, hwnd, 0x431, 0, 0);
                        let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| (l.width, l.height));
                        assert_eq!(format!("{first}, its image list set {} x {}", size.unwrap().0, size.unwrap().1), answer, "v6 {v6}, {name}");
                        continue;
                    }
                    let (when, rest) = step.split_once(": ").unwrap();
                    match when {
                        "made" | "after TB_SETPADDING" => {}
                        "after TB_SETBITMAPSIZE" => {
                            let n = numbers(name.split_once("TB_SETBITMAPSIZE ").unwrap().1);
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, n[0] as u32 | (n[1] as u32) << 16);
                        }
                        _ if when.starts_with("after TB_SETBITMAPSIZE ") => {
                            let n = numbers(when);
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, n[0] as u32 | (n[1] as u32) << 16);
                        }
                        "after TB_SETBUTTONSIZE 5 x 5" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 5 | 5 << 16);
                        }
                        "after WM_SETFONT" => {
                            let gui = font(&ctx, "MS Shell Dlg", -11);
                            toolbar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, gui, 0);
                        }
                        "after TB_AUTOSIZE" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x421, 0, 0);
                        }
                        "after TB_SETMAXTEXTROWS 0" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x43C, 0, 0);
                        }
                        "after TB_SETIMAGELIST 24 x 24" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, big);
                        }
                        "after TB_SETIMAGELIST 16 x 16" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, small);
                        }
                        "after TB_SETIMAGELIST 0" | "after TB_SETIMAGELIST 0 again" => {
                            toolbar_proc(&ctx, &mut memory, hwnd, 0x430, 0, 0);
                        }
                        "after TB_ADDBITMAP" => {}
                        "after the buttons" => match section {
                            "1040 padding" => add(&mut memory, u8::from(name.contains("standard images")), labels, false),
                            "1040 image lists" => add(&mut memory, 2, labels, autosize),
                            _ => add(&mut memory, 1, labels, false),
                        },
                        "after unlabelled buttons" => {
                            if name.contains("first") {
                                add(&mut memory, 0, false, true);
                            } else {
                                add(&mut memory, 2, false, false);
                            }
                        }
                        other => panic!("v6 {v6}, {name}: {other}"),
                    }
                    let count = toolbar_proc(&ctx, &mut memory, hwnd, 0x418, 0, 0);
                    let ours: Seen = (
                        size_of_buttons(&ctx, &mut memory, hwnd),
                        {
                            let pad = toolbar_proc(&ctx, &mut memory, hwnd, 0x456, 0, 0);
                            ((pad & 0xFFFF) as i32, (pad >> 16) as i32)
                        },
                        (0..count.min(3)).map(|i| item_rect(&ctx, &mut memory, hwnd, i)).collect(),
                    );
                    // The labels' line: OTW's, not 15.
                    let m = metrics(&ctx, hwnd);
                    let mut want = parse(rest);
                    let shown = labels && count > 0;
                    if shown && section != "1040 padding" {
                        let line = m.text_height;
                        let grow = if m.list { m.bitmap.1.max(line) - m.bitmap.1.max(15) } else { line - 15 };
                        want.0 .1 += grow;
                        for r in &mut want.2 {
                            r.bottom += grow;
                        }
                    }
                    out.push((when.to_string(), ours, want, shown || autosize || name.contains("first")));
                }
                out
            };
            let reference = |name: &str| name.replace(&name[name.find("TB_SETPADDING ").unwrap()..name.find(", then").unwrap()], "TB_SETPADDING 7 x 6");
            for (section, name, steps) in &cases {
                let ran = run(section, name, steps);
                let ref_case = (*section == "1040 padding" && name.contains("labelled")).then(|| {
                    let other = reference(name);
                    let (s, n, st) = cases.iter().find(|c| c.1 == other).unwrap();
                    run(s, n, st)
                });
                for (i, (when, ours, want, loose)) in ran.iter().enumerate() {
                    let what = format!("v6 {v6}, {name}, {when}");
                    assert_eq!(ours.1, want.1, "{what}: TB_GETPADDING");
                    assert_eq!(ours.2.len(), want.2.len(), "{what}: buttons");
                    for (o, w) in ours.2.iter().zip(&want.2) {
                        assert_eq!(o.top, w.top, "{what}: the buttons' top");
                    }
                    if let Some(r) = &ref_case {
                        let (_, ours_ref, want_ref, _) = &r[i];
                        let d = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0, a.1 - b.1);
                        assert_eq!(d(ours.0, ours_ref.0), d(want.0, want_ref.0), "{what}: from 7 x 6's");
                    } else if !*loose {
                        assert_eq!((ours.0, &ours.2), (want.0, &want.2), "{what}");
                    } else if when.contains("TB_SET") && !name.contains("BTNS_AUTOSIZE") {
                        // The images' size makes the buttons, labels or none.
                        assert_eq!(ours.0, want.0, "{what}");
                    } else {
                        assert_eq!(ours.0 .1, want.0 .1, "{what}: height");
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked >= 400, "{checked}");
    }

    /// #1008: where a status bar's last part ends, replayed from Windows
    /// Server 2025, comctl32 version 5 (`scripts/windows-oracle/bars1008.c`,
    /// run 50509578644, kept as `testdata/bars1008-windows.txt`; Server
    /// 2022 the same): 18 short of the bar's right with SBARS_SIZEGRIP or
    /// in a parent that was sizable when it was made, not under CCS_TOP;
    /// part 1 of two (100, -1) from 102.
    #[test]
    fn a_status_bar_leaves_room_for_a_grip_as_windows_does() {
        const ORACLE: &str = include_str!("testdata/bars1008-windows.txt");
        const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
        let cases: [(&str, u32, u32, i32); 6] = [
            ("no grip in a WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, 0, 404),
            ("SBARS_SIZEGRIP in a WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, SBARS_SIZEGRIP, 404),
            ("no grip, CCS_TOP, in a WS_OVERLAPPEDWINDOW", WS_OVERLAPPEDWINDOW, CCS_TOP, 404),
            ("no grip in a WS_POPUP | WS_THICKFRAME", user::WS_POPUP | user::WS_THICKFRAME, 0, 286),
            ("no grip in a WS_POPUP | WS_CAPTION", user::WS_POPUP | 0x00C0_0000, 0, 284),
            ("no grip in a WS_CHILD of a WS_OVERLAPPEDWINDOW", user::WS_CHILD, 0, 300),
        ];
        for (name, parent_style, style, width) in cases {
            let line = ORACLE.lines().find_map(|l| l.strip_prefix(&format!("  status bar, {name}: "))).unwrap();
            let windows = numbers(line.split_once("SB_GETRECT 0").unwrap().1);
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(8);
            let (parent, hwnd) = (0x300, 0x400);
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd: parent, style: parent_style, width, height: 200, visible: true, nc_override: Some((0, 0, 0, 0)), ..Default::default() });
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style: user::WS_CHILD | style, class: "msctls_statusbar32".into(), title: "Ready".into(), visible: true, ..Default::default() });
            }
            status_proc(&ctx, &mut memory, hwnd, 0x0001, 0, 0);
            let height = ctx.shared.borrow().gui.window(hwnd).unwrap().height;
            assert_eq!(status_proc(&ctx, &mut memory, hwnd, 0x40A, 0, 0x2_0000), 1, "{name}: SB_GETRECT");
            let rect = gdi::read_rect(&mut memory, 0x2_0000).unwrap();
            assert_eq!(rect, Rect::new(windows[0], windows[1], windows[2], height), "{name}");
            for (at, value) in [(0x2_1000, 100u32), (0x2_1004, u32::MAX)] {
                memory.write_u32(at, value).unwrap();
            }
            status_proc(&ctx, &mut memory, hwnd, 0x404, 2, 0x2_1000); // SB_SETPARTS
            status_proc(&ctx, &mut memory, hwnd, 0x40A, 1, 0x2_0000);
            assert_eq!(gdi::read_rect(&mut memory, 0x2_0000).unwrap(), Rect::new(windows[5], windows[6], windows[7], height), "{name}: part 1");
        }
        // Made before the parent was sizable: no room.
        let line = ORACLE.lines().find(|l| l.contains("made without WS_THICKFRAME, the parent sizable afterwards")).unwrap();
        assert!(line.ends_with("SB_GETRECT 0 0 2 404 22"), "{line}");
        assert_eq!((grip_room(0, false), grip_room(SBARS_SIZEGRIP, false), grip_room(0, true)), (0, 18, 18));
    }

    /// #488: a themed program's status bar is the theme's: the STATUS
    /// class's face with its line along the top, the panes framed by
    /// nothing (SP_PANE), the size grip SP_GRIPPER's 16 x 16 in the
    /// bottom-right corner; unthemed the classic sunken panes.
    #[test]
    fn a_themed_status_bar_draws_the_themes_bar_and_grip() {
        use crate::win32::uxtheme::look::{self, Class};
        let paint_with = |themed: bool| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let hwnd = 0x400;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "msctls_statusbar32".into(), style: SBARS_SIZEGRIP, width: 200, height: 22, visible: true, ..Default::default() });
            paint_status(&ctx, &mut memory, hwnd);
            let surface = ctx.shared.borrow().gdi.surfaces[&hwnd].clone();
            surface
        };
        let at = |s: &crate::win32::gfx::Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
        let s = paint_with(true);
        let bar = look::look(Class::Status, 0, 1).unwrap();
        assert_eq!(at(&s, 50, 0), bar.border.unwrap(), "the line along the top");
        assert_eq!(at(&s, 0, 10), bar.fill.unwrap(), "no pane frame");
        let grip = look::look(Class::Status, 3, 1).unwrap();
        assert_eq!(at(&s, 200 - 3, 22 - 3), grip.glyph_color, "the grip's corner dot");
        let s = paint_with(false);
        assert_eq!(at(&s, 0, 10), sys_color(16), "unthemed: the pane's sunken side");
        assert_eq!(at(&s, 50, 0), sys_color(15));
    }
}
