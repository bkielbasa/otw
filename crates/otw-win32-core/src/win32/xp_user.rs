//! USER32, GDI32, SHELL32 and ADVAPI32 functions of later Windows that
//! programs built for them import: Unicode menu and dialog functions,
//! keyboard-layout queries, frame controls, metafile stubs, file
//! operations and file information.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{
        crt,
        gdi::{self, sys_color},
        gfx::{self, Rect, Rgb},
        read_cstr_at,
        security::FileOp,
        shfileinfo::{system_icon_index, SYSTEM_IMAGES},
        unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt,
    },
};

/// Where SHGetStockIconInfo says the stock icons are.
const STOCK_ICON_FILE: &str = "imageres.dll";

/// The methods of UIAutomationCore's reserved values: IUnknown's.
pub const UIA_RESERVED_METHODS: &[&str] = &["UiaReserved_QueryInterface", "UiaReserved_AddRef", "UiaReserved_Release"];

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// UIAutomationCore's reserved value `which` (0 mixed attribute, 1 not
/// supported): one object each for the whole process, made the first
/// time it is asked for. Callers compare values with them by identity.
fn uia_reserved(ctx: &ApiContext, memory: &mut dyn GuestMemory, which: usize) -> u32 {
    let existing = ctx.shared.borrow().uia_reserved[which];
    if existing != 0 {
        return existing;
    }
    let object = ctx.shared.borrow_mut().heap.alloc(memory.ptr_size()).unwrap_or(0);
    if object != 0 {
        crate::win32::set_vtable(ctx, memory, object, UIA_RESERVED_METHODS);
        ctx.shared.borrow_mut().uia_reserved[which] = object;
    }
    object
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        // UIAutomationCore: no UI Automation clients are listening.
        "UiaClientsAreListening" | "UiaDisconnectAllProviders" => 0,
        "UiaDisconnectProvider" | "UiaGetReservedMixedAttributeValue" | "UiaGetReservedNotSupportedValue" => 1,
        "UiaReserved_AddRef" | "UiaReserved_Release" => 1,
        "UiaReserved_QueryInterface" => 3,
        "UiaHostProviderFromHwnd" | "UiaRaiseAutomationEvent" | "UiaLookupId" => 2,
        "UiaRaiseStructureChangedEvent" | "UiaReturnRawElementProvider" => 4,
        // (provider, property, the old and the new VARIANT by value: four
        // 32-bit slots each; a 64-bit call passes their addresses,
        // `x64::x64_only`, #2127.)
        "UiaRaiseAutomationPropertyChangedEvent" => 10,
        "SHDefExtractIconW" | "SHDefExtractIconA" => 6,
        "ExtractIconExW" | "ExtractIconExA" => 5,
        "PrivateExtractIconsW" | "PrivateExtractIconsA" => 8,
        "ExtractAssociatedIconW" | "ExtractAssociatedIconA" => 3,
        "ExtractAssociatedIconExW" | "ExtractAssociatedIconExA" => 4,
        "GetShortPathNameW" | "GetShortPathNameA" | "GetLongPathNameW" | "GetLongPathNameA" => 3,
        // cdecl: the caller pops; the count bounds the arguments read.
        // (buffer, format, ...): as many values as a format may use (#2958:
        // 8 gave a status bar's last four values zero).
        "wsprintfW" => 2 + crate::win32::printf::WSPRINTF_VALUES,
        "wvsprintfW" => 3,
        "ShowCursor" | "GetWindowContextHelpId" | "TrackMouseEvent" | "CloseWindow" | "OpenIcon"
        | "SHGetMalloc" | "SHGetDesktopFolder" | "ShellExecuteExW"
        | "ShellExecuteExA" | "SHFileOperationW" | "SHFileOperationA" => 1,
        "UnregisterHotKey" | "SetWindowContextHelpId" | "GetComboBoxInfo" | "CreateAcceleratorTableW"
        | "CreateAcceleratorTableA" | "CharLowerBuffW" | "CharUpperBuffW" | "GetTextMetricsW" | "ResetDCW"
        | "StartDocW" | "MapVirtualKeyA" | "MapVirtualKeyW" => 2,
        "MapVirtualKeyExW" | "MapVirtualKeyExA" | "GetKeyNameTextW" | "GetKeyNameTextA" | "AttachThreadInput"
        | "SetClassLongW" | "SetClassLongA" | "ExtractIconW" | "ExtractIconA" | "IsTextUnicode" | "SHGetStockIconInfo" | "SHGetImageList" => 3,
        "RegisterHotKey" | "SendNotifyMessageW" | "SendNotifyMessageA" | "GetMenuItemRect" | "GetMenuBarInfo" | "MenuItemFromPoint"
        | "DrawFrameControl" | "GetSystemPaletteEntries"
        | "DragQueryFileW" | "DragQueryFileA" | "MessageBoxW" => 4,
        "DialogBoxParamW" | "CreateDialogParamW" | "SHGetDataFromIDListW"
        | "SHGetFileInfoW" | "SHGetFileInfoA" | "SHGetFileInfo" => 5,
        "SendMessageCallbackW" | "SendMessageCallbackA" => 6,
        _ => return crate::win32::dlls::registry::xp_dialog_arg_count(name),
    })
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

/// The icon size of each SHIL_ list (SHIL_LARGE, SMALL, EXTRALARGE,
/// SYSSMALL, JUMBO and 5), as Windows has them (run 51515553840).
const SYSTEM_LIST_SIZES: [u32; 6] = [32, 16, 48, 16, 256, 12];

/// The SHIL_ lists past the two `system_image_lists` (SHGetImageList).
#[derive(Default)]
struct MoreSystemLists([u32; 4]);

/// The system image list `which` (a SHIL_ number), made at first use:
/// SHGetFileInfo's large and small lists are SHIL_LARGE's and SHIL_SMALL's.
fn system_image_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, which: u32) -> u32 {
    let at = which as usize;
    let made = if at < 2 { ctx.shared.borrow().system_image_lists[at] } else { ctx.shared.borrow_mut().ext.get_mut::<MoreSystemLists>().0[at - 2] };
    if made != 0 {
        return made;
    }
    let size = SYSTEM_LIST_SIZES[at];
    let handle = call(ctx, memory, "COMCTL32.dll", "ImageList_Create", &[size, size, 0x21, 4, 4]);
    // The shell's own references: two (SHGetImageList's first answer
    // holds three on Windows, run 51529322496). Its images: the shell's
    // and the system icons SHGetFileInfo's and SHGetStockIconInfo's
    // indexes name.
    if handle != 0 {
        call(ctx, memory, "COMCTL32.dll", "OTW_IL_AddRef", &[handle]);
        for image in SYSTEM_IMAGES {
            let icon = crate::win32::shfileinfo::icon_handle(ctx, memory, image);
            call(ctx, memory, "COMCTL32.dll", "ImageList_ReplaceIcon", &[handle, u32::MAX, icon]);
        }
        // (Up to the first image files bring, 50 as on Windows, then those
        // the process met already, #1991.)
        let document = crate::win32::shfileinfo::SystemImage::Shell(crate::win32::icon::ShellIcon::Document);
        for _ in SYSTEM_IMAGES.len() as u32..crate::win32::shfileinfo::FIRST_ADDED {
            let icon = crate::win32::shfileinfo::icon_handle(ctx, memory, document);
            call(ctx, memory, "COMCTL32.dll", "ImageList_ReplaceIcon", &[handle, u32::MAX, icon]);
        }
        for icon in crate::win32::shfileinfo::added_icons(ctx) {
            call(ctx, memory, "COMCTL32.dll", "ImageList_ReplaceIcon", &[handle, u32::MAX, icon]);
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    if at < 2 {
        shared.system_image_lists[at] = handle;
    } else {
        shared.ext.get_mut::<MoreSystemLists>().0[at - 2] = handle;
    }
    handle
}

/// The system image lists made so far.
pub(crate) fn system_lists(ctx: &ApiContext) -> Vec<u32> {
    let mut shared = ctx.shared.borrow_mut();
    let mut lists = shared.system_image_lists.to_vec();
    lists.extend(shared.ext.get_mut::<MoreSystemLists>().0);
    lists.retain(|&list| list != 0);
    lists
}

/// Whether `list` is one of the system image lists (ImageList_Destroy
/// leaves their images, as on Windows, run 51529322496).
pub fn is_system_image_list(ctx: &ApiContext, list: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    list != 0 && (shared.system_image_lists.contains(&list) || shared.ext.get_mut::<MoreSystemLists>().0.contains(&list))
}

/// SHGetImageList(list, riid, ppv): the system image list as IImageList,
/// IImageList2 or IUnknown, the same pointer each time, a reference added
/// (comctl32's image list is its IImageList object, #1865); another
/// interface is E_NOINTERFACE and a list past SHIL_LAST E_INVALIDARG,
/// `ppv` NULL.
fn get_image_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, which: u32, riid: u64, out: u64) -> u32 {
    const E_INVALIDARG: u32 = 0x8007_0057;
    const E_NOINTERFACE: u32 = 0x8000_4002;
    const IIDS: [[u8; 16]; 3] = [
        // IID_IImageList {46EB5926-582E-4017-9FDF-E8998DAA0950}
        [0x26, 0x59, 0xEB, 0x46, 0x2E, 0x58, 0x17, 0x40, 0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50],
        // IID_IImageList2 {192B9D83-50FC-457B-90A0-2B82A8B5DAE1}
        [0x83, 0x9D, 0x2B, 0x19, 0xFC, 0x50, 0x7B, 0x45, 0x90, 0xA0, 0x2B, 0x82, 0xA8, 0xB5, 0xDA, 0xE1],
        // IID_IUnknown {00000000-0000-0000-C000-000000000046}
        [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
    ];
    if out == 0 {
        return E_INVALIDARG;
    }
    let (result, list) = if which as usize >= SYSTEM_LIST_SIZES.len() {
        (E_INVALIDARG, 0)
    } else if !memory.read_bytes_at(riid, 16).is_some_and(|iid| IIDS.iter().any(|known| iid == known)) {
        (E_NOINTERFACE, 0)
    } else {
        let list = system_image_list(ctx, memory, which);
        if list != 0 {
            call(ctx, memory, "COMCTL32.dll", "OTW_IL_AddRef", &[list]);
        }
        (0, list)
    };
    let _ = memory.write_ptr_at(out, u64::from(list));
    result
}

/// A wide string as ANSI, at a whole address (a 64-bit program's may be
/// above 4 GiB, #2080).
fn wide_text_at(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    unicode::wide_to_ansi(&unicode::read_wstr_at(memory, va))
}

/// A temporary guest copy of an ANSI string (freed by the caller).
fn temp_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &[u8]) -> u32 {
    let va = ctx.shared.borrow_mut().heap.alloc(text.len() as u32 + 1).unwrap_or(0);
    let _ = memory.write_bytes(va, &[text, b"\0"].concat());
    va
}

fn free(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

/// Virtual keys with their scan codes and key names.
const KEYS: &[(u32, u32, &str)] = &[
    (0x08, 0x0E, "Backspace"),
    (0x09, 0x0F, "Tab"),
    (0x0D, 0x1C, "Enter"),
    (0x10, 0x2A, "Shift"),
    (0x11, 0x1D, "Ctrl"),
    (0x12, 0x38, "Alt"),
    (0x13, 0x45, "Pause"),
    (0x14, 0x3A, "Caps Lock"),
    (0x1B, 0x01, "Esc"),
    (0x20, 0x39, "Space"),
    (0x21, 0x49, "Page Up"),
    (0x22, 0x51, "Page Down"),
    (0x23, 0x4F, "End"),
    (0x24, 0x47, "Home"),
    (0x25, 0x4B, "Left"),
    (0x26, 0x48, "Up"),
    (0x27, 0x4D, "Right"),
    (0x28, 0x50, "Down"),
    (0x2C, 0x37, "Print Screen"),
    (0x2D, 0x52, "Insert"),
    (0x2E, 0x53, "Delete"),
    (0x6A, 0x37, "Num *"),
    (0x6B, 0x4E, "Num +"),
    (0x6D, 0x4A, "Num -"),
    (0x6F, 0x35, "Num /"),
    // After Delete, which has the same scan code (extended): VK_DECIMAL.
    (0x6E, 0x53, "Num Del"),
    (0xBA, 0x27, ";"),
    (0xBB, 0x0D, "="),
    (0xBC, 0x33, ","),
    (0xBD, 0x0C, "-"),
    (0xBE, 0x34, "."),
    (0xBF, 0x35, "/"),
    (0xC0, 0x29, "`"),
    (0xDB, 0x1A, "["),
    (0xDC, 0x2B, "\\"),
    (0xDD, 0x1B, "]"),
    (0xDE, 0x28, "'"),
];
const LETTER_SCANS: &[u8; 26] = b"\x1e\x30\x2e\x20\x12\x21\x22\x23\x17\x24\x25\x26\x32\x31\x18\x19\x10\x13\x1f\x14\x16\x2f\x11\x2d\x15\x2c";
const DIGIT_SCANS: [u32; 10] = [0x0B, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A];

/// The scan code (set 1) of a virtual key on a US keyboard: what
/// MapVirtualKey(MAPVK_VK_TO_VSC) answers, and what key messages carry in
/// lParam bits 16-23.
pub fn scan_of(vk: u32) -> u32 {
    match vk {
        0x30..=0x39 => DIGIT_SCANS[(vk - 0x30) as usize],
        0x41..=0x5A => LETTER_SCANS[(vk - 0x41) as usize] as u32,
        0x70..=0x79 => 0x3B + (vk - 0x70),
        0x7A | 0x7B => 0x57 + (vk - 0x7A),
        0x60..=0x69 => [0x52, 0x4F, 0x50, 0x51, 0x4B, 0x4C, 0x4D, 0x47, 0x48, 0x49][(vk - 0x60) as usize],
        _ => KEYS.iter().find(|k| k.0 == vk).map(|k| k.1).unwrap_or(0),
    }
}

pub(crate) fn vk_of(scan: u32) -> u32 {
    if let Some(i) = DIGIT_SCANS.iter().position(|&s| s == scan) {
        return 0x30 + i as u32;
    }
    if let Some(i) = LETTER_SCANS.iter().position(|&s| s as u32 == scan) {
        return 0x41 + i as u32;
    }
    match scan {
        0x3B..=0x44 => 0x70 + scan - 0x3B,
        0x57 | 0x58 => 0x7A + scan - 0x57,
        _ => KEYS.iter().find(|k| k.1 == scan).map(|k| k.0).unwrap_or(0),
    }
}

fn key_name(scan: u32, extended: bool) -> String {
    let vk = vk_of(scan);
    match vk {
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        _ => {
            // Without the extended bit the arrows and the block above them
            // are the keypad's.
            let name = KEYS.iter().find(|k| k.1 == scan).map(|k| k.2).unwrap_or("");
            if !extended && scan == 0x53 {
                "Num Del".to_string()
            } else if !extended && matches!(scan, 0x47..=0x52) && scan != 0x4A && scan != 0x4E {
                format!("Num {}", [7, 8, 9, 0, 4, 5, 6, 0, 1, 2, 3, 0, 0].get((scan - 0x47) as usize).copied().unwrap_or(0))
            } else {
                name.to_string()
            }
        }
    }
}

/// A colour DrawFrameControl fills with: a system colour's, or its own.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FrameColor {
    Sys(u32),
    Rgb(Rgb),
}

/// What DrawFrameControl draws in `rect`: rectangles filled with a
/// colour, in order (the face, its edges, then the glyph).
fn frame_fills(rect: Rect, kind: u32, state: u32) -> Vec<(Rect, FrameColor)> {
    use FrameColor::{Rgb as Own, Sys};
    let pushed = state & 0x200 != 0; // DFCS_PUSHED
    let checked = state & 0x400 != 0; // DFCS_CHECKED
    let Rect { left, top, right, bottom } = rect;
    let mut fills = Vec::new();
    let frame = |fills: &mut Vec<(Rect, FrameColor)>, tl: FrameColor, br: FrameColor, inset: i32| {
        fills.push((Rect::new(left + inset, top + inset, right - inset, top + inset + 1), tl));
        fills.push((Rect::new(left + inset, top + inset, left + inset + 1, bottom - inset), tl));
        fills.push((Rect::new(left + inset, bottom - inset - 1, right - inset, bottom - inset), br));
        fills.push((Rect::new(right - inset - 1, top + inset, right - inset, bottom - inset), br));
    };
    // DFC_BUTTON, not DFCS_BUTTONPUSH (0x10): a check box (0), radio (4)
    // or three-state (8) button, a sunken box. Pushed or inactive its
    // inside is the face's grey, the tick of an inactive one is grey too
    // (`obm2717.c`, #2717).
    if kind == 4 && state & 0x10 == 0 {
        let grey = state & 0x300 != 0 || state & 8 != 0 && checked;
        fills.push((rect, if grey { Sys(15) } else { Own(0xFFFFFF) }));
        frame(&mut fills, Sys(16), Sys(20), 0);
        frame(&mut fills, Sys(21), Sys(15), 1);
        if checked && state & 4 == 0 {
            // The tick: seven columns, each three high.
            let ink = if state & 0x108 != 0 { Sys(16) } else { Own(0) };
            let (x, y) = ((left + right - 7) / 2, (top + bottom - 7) / 2);
            for (column, down) in [2, 3, 4, 3, 2, 1, 0].into_iter().enumerate() {
                let x = x + column as i32;
                fills.push((Rect::new(x, y + down, x + 1, y + down + 3), ink));
            }
        } else if checked {
            let (cx, cy) = ((left + right) / 2, (top + bottom) / 2);
            fills.push((Rect::new(cx - 3, cy - 1, cx + 3, cy + 2), Own(0)));
        }
        return fills;
    }
    fills.push((rect, Sys(15)));
    if pushed || checked {
        frame(&mut fills, Sys(16), Sys(16), 0);
    } else {
        frame(&mut fills, Sys(20), Sys(21), 0);
        frame(&mut fills, Sys(22), Sys(16), 1);
    }
    // DFC_SCROLL (3) and DFC_CAPTION (1) glyphs: a small arrow or cross.
    let (cx, cy) = ((left + right) / 2, (top + bottom) / 2);
    match (kind, state & 0xF) {
        (3, glyph @ 0..=3) => {
            for i in 0..4 {
                if glyph <= 1 {
                    let y = if glyph == 0 { cy - 2 + i } else { cy + 1 - i };
                    fills.push((Rect::new(cx - i, y, cx + i + 1, y + 1), Own(0)));
                } else {
                    let x = if glyph == 2 { cx - 2 + i } else { cx + 1 - i };
                    fills.push((Rect::new(x, cy - i, x + 1, cy + i + 1), Own(0)));
                }
            }
        }
        (1, 0) => {
            for i in 0..7 {
                fills.push((Rect::new(cx - 3 + i, cy - 3 + i, cx - 1 + i, cy - 2 + i), Own(0)));
                fills.push((Rect::new(cx + 2 - i, cy - 3 + i, cx + 4 - i, cy - 2 + i), Own(0)));
            }
        }
        _ => {}
    }
    fills
}

/// DrawFrameControl's rectangles in their colours, for a picture of them.
pub(super) fn frame_control_colours(rect: Rect, kind: u32, state: u32) -> Vec<(Rect, Rgb)> {
    let colour = |colour| match colour {
        FrameColor::Sys(index) => sys_color(index),
        FrameColor::Rgb(c) => c,
    };
    frame_fills(rect, kind, state).into_iter().map(|(r, c)| (r, colour(c))).collect()
}

/// DrawFrameControl: its fills. On a metafile DC each is a FillRect, of
/// the system colour's brush or a solid one, so the metafile has the
/// GDI calls the drawing is made of (#359).
fn draw_frame(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, rect: Rect, kind: u32, state: u32) {
    let fills = frame_fills(rect, kind, state);
    if crate::win32::emfdc::is_recording(ctx, hdc) {
        let va = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
        for (r, colour) in fills {
            if r.right <= r.left || r.bottom <= r.top {
                continue;
            }
            let _ = gdi::write_rect(memory, va, r);
            match colour {
                FrameColor::Sys(index) => {
                    call(ctx, memory, "USER32.dll", "FillRect", &[hdc, va, index + 1]);
                }
                FrameColor::Rgb(c) => {
                    let brush = call(ctx, memory, "GDI32.dll", "CreateSolidBrush", &[c]);
                    call(ctx, memory, "USER32.dll", "FillRect", &[hdc, va, brush]);
                    call(ctx, memory, "GDI32.dll", "DeleteObject", &[brush]);
                }
            }
        }
        free(ctx, va);
        return;
    }
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let mono = gfx::MonoColors { foreground: 0, background: 0xFFFFFF };
        for (r, colour) in fills {
            let colour = match colour {
                FrameColor::Sys(index) => sys_color(index),
                FrameColor::Rgb(c) => c,
            };
            let device = dctx.rect(r.left, r.top, r.right, r.bottom);
            target.fill_rect(device, &gfx::Fill::Solid(colour), gfx::R2_COPYPEN, (0, 0), mono);
        }
    });
}

/// The names of a module's resources of one type: ids, or strings.
/// The module whose icons ExtractIconEx gives for `file`: the program's
/// own, or a DLL it loaded, by file name.
fn icon_module(ctx: &ApiContext, file: &[u8]) -> Option<u32> {
    let base = |path: &[u8]| path.rsplit(|&c| c == b'\\' || c == b'/').next().map(|n| n.to_ascii_lowercase()).unwrap_or_default();
    let wanted = base(file);
    if wanted.is_empty() {
        return None;
    }
    if base(&ctx.shared.borrow().program_path) == wanted {
        return Some(ctx.image_base);
    }
    ctx.modules.borrow().iter().find(|m| base(m.name.as_bytes()) == wanted).map(|m| m.image_base)
}

/// Where a file's icons come from: a module the process has loaded (its
/// icon groups' names), or the file on disk, read without loading it.
enum IconFile {
    Module(u32, Vec<Result<u32, Vec<u8>>>),
    File(Vec<crate::win32::icon::FileIconGroup>),
}

/// Why a file gives no icons.
#[derive(Debug, PartialEq, Eq)]
enum NoIcons {
    /// The file is not there (or may not be read).
    Missing,
    /// It is there, but neither a program file nor an `.ico` file.
    NotIconFile,
}

/// The icons of `file`: the program's own or a DLL it loaded, else the
/// file's (a `.exe`/`.dll` or `.ico` on disk, #523).
fn icon_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: &[u8]) -> Result<IconFile, NoIcons> {
    if let Some(module) = icon_module(ctx, file) {
        let names = resource_names(ctx, memory, module, 14, false);
        if !names.is_empty() {
            return Ok(IconFile::Module(module, names));
        }
    }
    if file.is_empty() {
        return Err(NoIcons::Missing);
    }
    let bytes = crt::resolve(ctx, file, FileOp::Read).ok().filter(|path| path.is_file()).and_then(|path| std::fs::read(path).ok()).ok_or(NoIcons::Missing)?;
    crate::win32::icon::file_icon_groups(&bytes).map(IconFile::File).ok_or(NoIcons::NotIconFile)
}

impl IconFile {
    fn count(&self) -> u32 {
        match self {
            IconFile::Module(_, names) => names.len() as u32,
            IconFile::File(groups) => groups.len() as u32,
        }
    }

    /// The place of the group `index` names: its place, or with a
    /// negative index the group with resource id -`index`.
    fn position(&self, index: i32) -> Option<usize> {
        if let Ok(place) = usize::try_from(index) {
            return (place < self.count() as usize).then_some(place);
        }
        let id = index.unsigned_abs();
        match self {
            IconFile::Module(_, names) => names.iter().position(|name| *name == Ok(id)),
            IconFile::File(groups) => groups.iter().position(|group| group.name == id),
        }
    }

    /// A new icon handle of group `place` at `size` pixels, with the
    /// `RT_ICON` id of the image drawn.
    fn handle(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, place: usize, size: i32) -> Option<(u32, u32)> {
        match self {
            IconFile::File(groups) => crate::win32::icon::group_handle(ctx, groups.get(place)?, size),
            IconFile::Module(module, names) => {
                let name = match names.get(place)? {
                    Ok(id) => crate::win32::user::ResName::Id(*id),
                    Err(text) => crate::win32::user::ResName::Name(String::from_utf8_lossy(text).into_owned()),
                };
                let large = crate::win32::icon::load(ctx, memory, *module, &name, size)?;
                let small = if size <= 16 { large.clone() } else { crate::win32::icon::load(ctx, memory, *module, &name, 16)? };
                let handle = ctx.shared.borrow_mut().alloc_user_handle();
                ctx.shared.borrow_mut().gui.icons.insert(handle, crate::win32::icon::Icon { large, small });
                // Its planes, drawn as Windows draws them (#2106).
                crate::win32::icon::remember_resource_planes(ctx, memory, handle, *module, &name, size, size > 16);
                Some((handle, 0))
            }
        }
    }
}

/// A new icon handle (32 and 16 pixels) of `file`'s icon group `index`
/// (its place, or -its resource id); None for a file without it.
pub(crate) fn file_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: &[u8], index: i32) -> Option<u32> {
    let source = icon_file(ctx, memory, file).ok()?;
    let place = source.position(index)?;
    source.handle(ctx, memory, place, 32).map(|(handle, _)| handle)
}

/// `PrivateExtractIcons(file, index, cx, cy, icons, ids, count, flags)`:
/// `count` icons from group `index` on, each at `cx` (a second size in
/// the high word: two handles a group, the second at that size). With no
/// `icons`, how many groups the file has.
///
/// As Windows answered `scripts/windows-oracle/gui2261b.c` (part
/// `icons`, #2261; `xp_user_icon_missing_tests`): a file that is not
/// there, or no name at all, is 0xFFFFFFFF only when icons are asked
/// for (the count asked of it is 0, so a program that sizes its array
/// by the count makes none), with ERROR_FILE_NOT_FOUND, or
/// ERROR_INVALID_PARAMETER for no name; the slots asked for are then
/// NULL and their ids 0xFFFFFFFF, as are the slots past the icons a
/// file has. A file that has no icons: 0.
fn private_extract_icons(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: &[u8], index: i32, cx: u32, icons: u64, ids: u64, count: u32) -> u32 {
    const ERROR_FILE_NOT_FOUND: u32 = 2;
    const ERROR_INVALID_PARAMETER: u32 = 87;
    const ERROR_RESOURCE_DATA_NOT_FOUND: u32 = 1812;
    let ptr = memory.ptr_size();
    // (The most slots cleared: what a program can have room for.)
    let clear = |memory: &mut dyn GuestMemory, from: u32| {
        for slot in from..count.min(4096) {
            let _ = memory.write_ptr_at(icons + u64::from(slot * ptr), 0);
            if ids != 0 {
                let _ = memory.write_u32_at(ids + u64::from(slot) * 4, u32::MAX);
            }
        }
    };
    let source = match icon_file(ctx, memory, file) {
        Ok(source) => source,
        Err(NoIcons::Missing) => {
            // A module of the process, or a system DLL OTW has no file
            // of (found by its bare name, as Windows finds shell32.dll):
            // there, without icons.
            let bare = !file.iter().any(|&c| c == b'\\' || c == b'/' || c == b':');
            let system = bare && !file.is_empty() && crate::win32::dlls::builtin_dll(&String::from_utf8_lossy(file));
            let there = system || icon_module(ctx, file).is_some();
            ctx.shared.borrow_mut().last_error = match (there, file.is_empty()) {
                (true, _) => ERROR_RESOURCE_DATA_NOT_FOUND,
                (false, true) => ERROR_INVALID_PARAMETER,
                (false, false) => ERROR_FILE_NOT_FOUND,
            };
            if icons != 0 {
                clear(memory, 0);
            }
            return if there || icons == 0 { 0 } else { u32::MAX };
        }
        // (A file that is no program or icon file: the last error left.)
        Err(NoIcons::NotIconFile) => {
            if icons != 0 {
                clear(memory, 0);
            }
            return 0;
        }
    };
    if icons == 0 {
        return source.count();
    }
    let sizes: Vec<i32> = [cx & 0xFFFF, cx >> 16].into_iter().filter(|&n| n != 0).map(|n| n as i32).collect();
    let per_group = sizes.len().max(1) as u32;
    let Some(first) = source.position(index) else {
        clear(memory, 0);
        return 0;
    };
    let groups = if index < 0 { 1 } else { count / per_group };
    let mut made = 0;
    for group in 0..groups {
        for (n, &size) in sizes.iter().enumerate() {
            let Some((handle, id)) = source.handle(ctx, memory, first + group as usize, if size == 0 { 32 } else { size }) else {
                clear(memory, made);
                return made;
            };
            let slot = group * per_group + n as u32;
            let _ = memory.write_ptr_at(icons + u64::from(slot * ptr), u64::from(handle));
            if ids != 0 {
                let _ = memory.write_u32_at(ids + u64::from(slot) * 4, id);
            }
            made += 1;
        }
    }
    made
}

/// (`kind` whole: a 64-bit program's type name above 4 GiB, its low half
/// under 0x10000 an integer ID, #2028.)
fn resource_names(ctx: &ApiContext, memory: &mut dyn GuestMemory, module: u32, kind: u64, wide: bool) -> Vec<Result<u32, Vec<u8>>> {
    let _ = ctx;
    let Some(root) = crate::win32::user::resource_directory(memory, module) else { return Vec::new() };
    let read_u16 = |memory: &mut dyn GuestMemory, va: u32| memory.read_bytes(va, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap_or(0);
    let string_at = |memory: &mut dyn GuestMemory, va: u32| -> Vec<u8> {
        let length = read_u16(memory, va);
        let bytes = memory.read_bytes(va + 2, length as usize * 2).unwrap_or_default();
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        unicode::wide_to_ansi(&units)
    };
    let wanted: Result<u32, Vec<u8>> = if kind < 0x10000 {
        Ok(kind as u32)
    } else if wide {
        Err(wide_text_at(memory, kind).to_ascii_uppercase())
    } else {
        Err(read_cstr_at(memory, kind).to_ascii_uppercase())
    };
    let entries = |memory: &mut dyn GuestMemory, directory: u32| -> Vec<(u32, u32)> {
        let count = read_u16(memory, directory + 12) + read_u16(memory, directory + 14);
        (0..count)
            .map(|i| (memory.read_u32(directory + 16 + i * 8).unwrap_or(0), memory.read_u32(directory + 20 + i * 8).unwrap_or(0)))
            .collect()
    };
    let types = entries(memory, root);
    let Some(&(_, names)) = types.iter().find(|(id, _)| match &wanted {
        Ok(wanted) => id & 0x8000_0000 == 0 && id == wanted,
        Err(wanted) => id & 0x8000_0000 != 0 && string_at(memory, root + (id & 0x7FFF_FFFF)).to_ascii_uppercase() == *wanted,
    }) else {
        return Vec::new();
    };
    if names & 0x8000_0000 == 0 {
        return Vec::new();
    }
    entries(memory, root + (names & 0x7FFF_FFFF))
        .into_iter()
        .map(|(id, _)| if id & 0x8000_0000 != 0 { Err(string_at(memory, root + (id & 0x7FFF_FFFF))) } else { Ok(id) })
        .collect()
}

/// The NUL-separated list of a SHFILEOPSTRUCT path field, each string
/// as its units (bytes of an A one).
/// (At its whole address: a 64-bit program's may be above 4 GiB, #2080.)
fn unit_list(memory: &mut dyn GuestMemory, mut va: u64, wide: bool) -> Vec<Vec<u16>> {
    let mut list = Vec::new();
    if va == 0 {
        return list;
    }
    loop {
        let text: Vec<u16> = if wide { unicode::read_wstr_at(memory, va) } else { read_cstr_at(memory, va).into_iter().map(u16::from).collect() };
        if text.is_empty() {
            break;
        }
        va += (text.len() as u64 + 1) * if wide { 2 } else { 1 };
        list.push(text);
    }
    list
}

/// A SHFILEOPSTRUCT's paths, in UTF-8: whole from a W function, from the
/// code page for an A one (#706).
fn file_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<Vec<u8>> {
    unit_list(memory, va, wide)
        .iter()
        .map(|text| if wide { crt::wide_path(text) } else { crt::path_in(ctx, memory, text.iter().map(|&unit| unit as u8).collect()) })
        .collect()
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// SHFileOperation's move, copy, delete and rename on drive C:, its
/// wildcards those of `fileop_names`.
fn file_operation(ctx: &ApiContext, function: u32, from: &[Vec<u8>], to: &[Vec<u8>], files_only: bool) -> u32 {
    use crate::win32::fileop_names;
    let sources = match fileop_names::sources(ctx, function, from, files_only) {
        Ok(sources) => sources,
        Err(code) => return code,
    };
    if let Err(code) = fileop_names::make_destination(ctx, function, from, to) {
        return code;
    }
    for (index, source) in &sources {
        let source_op =if function == 2 { FileOp::Read } else { FileOp::Delete };
        let source_host = match crt::resolve(ctx, source, source_op) {
            Ok(host) => host,
            Err(5) => return 0x78, // DE_ACCESSDENIEDSRC
            Err(_) => return 2,
        };
        // A running program's or a loaded DLL's file (`image2451.c`,
        // #2451): deleted 0x20.
        use crate::win32::shares::{self, loaded::Removal};
        if function == 3 && source_host.is_file() && shares::with(|s| s.may_remove(&source_host.to_string_lossy(), Removal::DELETE_FILE)).is_err() {
            return 0x20;
        }
        let result = match function {
            3 => {
                let removed = if source_host.is_dir() { std::fs::remove_dir_all(&source_host) } else { std::fs::remove_file(&source_host) };
                if removed.is_ok() {
                    crt::note_deleted(&source_host);
                }
                removed
            }
            1 | 2 | 4 => {
                let target = to.get(*index).or(to.first()).cloned().unwrap_or_default();
                // Into an existing folder unless renaming one item.
                let mut target = target;
                if function != 4 && crt::host_path_in(ctx, &target).is_some_and(|host| host.is_dir()) {
                    if let Some(name) = source_host.file_name() {
                        target.push(b'\\');
                        target.extend_from_slice(name.to_string_lossy().as_bytes());
                    }
                }
                let target_host = match crt::resolve(ctx, &target, FileOp::Write) {
                    Ok(host) => host,
                    Err(5) => return 0x78, // DE_ACCESSDENIEDSRC
                    Err(_) => return 2,
                };
                // (Copied over 0x7C, a data file 0x4C8; moved over 0x78.)
                let place = target_host.to_string_lossy().into_owned();
                let refused = match function {
                    2 => shares::with(|s| s.may_copy_over(&place)).err().map(|code| if code == 32 { 0x7C } else { code }),
                    _ if place != source_host.to_string_lossy() => shares::with(|s| s.may_take_place(&place)).err().map(|_| 0x78),
                    _ => None,
                };
                if let Some(code) = refused {
                    return code;
                }
                match function {
                    2 => {
                        let new = !target_host.exists();
                        let copied = copy_tree(&source_host, &target_host);
                        if copied.is_ok() && new {
                            crt::note_made(&crate::win32::security::handles::effective(ctx), &target_host);
                        }
                        copied
                    }
                    _ => {
                        let moved = shares::File::of(&source_host.to_string_lossy());
                        crt::move_host(&source_host, &target_host).inspect(|()| {
                            shares::with(|s| s.rename(&moved, &place));
                            crt::note_moved(&source_host, &target_host);
                        })
                    }
                }
            }
            _ => return 0x78, // DE_INVALIDFILES
        };
        if result.is_err() {
            return 0x7C; // DE_INVALIDFILES
        }
    }
    0
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // A 64-bit program's pointer argument whole: its strings, structures
    // and outs may be above 4 GiB (#2080).
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    match name {
        // GetMenuItemRect(hwnd, menu, item, rect): a menu bar item's
        // rectangle on the screen (a mirrored window's from its right:
        // on Windows File and Edit of a window at 120..420 are at
        // 380..412 and 346..380, #822, run 50310332519), or an open
        // popup's item's (#844).
        "GetMenuItemRect" => {
            let rect = crate::win32::dlls::registry::menu().item_rect(&ctx.shared.borrow(), args[0], args[1], args[2]);
            match rect {
                Some(rect) if whole(3) != 0 => {
                    let _ = crate::win32::gdi::write_rect_at(memory, whole(3), rect);
                    ok(1)
                }
                _ => ok(0),
            }
        }
        // MenuItemFromPoint(hwnd, menu, POINT on the screen): the item
        // there, or -1 (#922).
        "MenuItemFromPoint" => ok(crate::win32::dlls::registry::menu().item_from_point(&ctx.shared.borrow(), args[0], args[1], args[2] as i32, args[3] as i32) as u32),
        // GetMenuBarInfo(hwnd, object, item, MENUBARINFO*).
        "GetMenuBarInfo" => {
            // (OBJID_SYSMENU: the system menu is made when first asked for.)
            if args[1] == 0xFFFF_FFFF {
                crate::win32::dlls::registry::menu().ensure_sys_menu(ctx, args[0]);
            }
            let info = crate::win32::dlls::registry::menu().bar_info(&ctx.shared.borrow(), args[0], args[1], args[2]);
            match info {
                Ok(info) if whole(3) != 0 => {
                    crate::win32::dlls::registry::write_bar_info(memory, whole(3), &info);
                    ok(1)
                }
                Ok(_) => ok(0),
                Err(error) => {
                    if error != 0 {
                        ctx.shared.borrow_mut().last_error = error;
                    }
                    ok(0)
                }
            }
        }
        "wsprintfW" | "wvsprintfW" => {
            // %s and %c are wide here and %S/%C narrow: swap them for the
            // formatter. The text is formatted in UTF-8, whole (#706: a
            // path made with wsprintfW lost what the code page lacks).
            // (The buffer, format, va_list and strings whole, a 64-bit
            // program's arguments 8-byte slots, #2063.)
            let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
            let format: Vec<u8> = String::from_utf16_lossy(&unicode::read_wstr_at(memory, arg(1))).into_bytes();
            let mut swapped = Vec::with_capacity(format.len());
            let mut in_spec = false;
            for &b in &format {
                if in_spec {
                    let mapped = match b {
                        b's' => b'S',
                        b'S' => b's',
                        b'c' => b'C',
                        b'C' => b'c',
                        _ => b,
                    };
                    swapped.push(mapped);
                    if b.is_ascii_alphabetic() && !b"hlLIwq".contains(&b) || b == b'%' || !b.is_ascii() {
                        in_spec = false;
                    }
                    continue;
                }
                swapped.push(b);
                in_spec = b == b'%';
            }
            // wvsprintfW takes its arguments as a va_list.
            let x64 = memory.ptr_size() == 8;
            let text = if name == "wvsprintfW" {
                crate::win32::printf::format_wsprintf_slots(memory, &swapped, &[], Some(arg(2)), true, x64)
            } else {
                let values: Vec<u64> = (2..args.len()).map(arg).collect();
                crate::win32::printf::format_wsprintf_slots(memory, &swapped, &values, None, true, x64)
            };
            let units: Vec<u16> = String::from_utf8_lossy(&text).encode_utf16().collect();
            unicode::write_wide_at(memory, arg(0), &units, true);
            Some(ApiOutcome::new(units.len() as u32, if name == "wvsprintfW" { 3 } else { 0 }))
        }
        // The text and caption whole (#714), not through the code page, at
        // their whole addresses (a .NET program's strings are in its GC
        // heap above 4 GiB, #1995).
        "MessageBoxW" => {
            let text = unicode::read_wstr_at(memory, crate::win32::x64::whole_arg(ctx, args, 1));
            let caption = unicode::read_wstr_at(memory, crate::win32::x64::whole_arg(ctx, args, 2));
            ok(crate::win32::dlls::registry::message_box_wide(ctx, memory, args[0], &text, &caption, args[3], true))
        }
        // ── Dialogs: the dialog procedure speaks Unicode ──
        "DialogBoxParamW" | "CreateDialogParamW" => {
            unicode::mark_unicode(ctx, args[3]);
            // (A name whole: a resource number is the whole value under
            // 0x10000.)
            let template = if whole(1) >= 0x10000 {
                let text = wide_text_at(memory, whole(1));
                temp_string(ctx, memory, &text)
            } else {
                args[1]
            };
            // (The A call's own whole arguments: the program's passed on,
            // the template's copy, #2066.)
            let own = [whole(0), u64::from(template), whole(2), whole(3), whole(4)];
            let result = crate::win32::x64::as_call(ctx, &own, || call(ctx, memory, "USER32.dll", &name.replace('W', "A"), &[args[0], template, args[2], args[3], args[4]]));
            if template != args[1] {
                free(ctx, template);
            }
            ok(result)
        }
        // ── Window classes ──
        "SetClassLongW" | "SetClassLongA" => {
            if args[1] as i32 >= 0 {
                // A LONG of the class's extra bytes (#308).
                return ok(crate::win32::user::class_extra(ctx, args[0], args[1], 4, Some(u64::from(args[2]))).unwrap_or(0) as u32);
            }
            // GCLP_MENUNAME: copied (#2709).
            if args[1] as i32 == -8 {
                return ok(crate::win32::user::classmenu::set(ctx, memory, args[0], whole(2), name.ends_with('W')));
            }
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            let Some(class) = crate::win32::user::class_of_window_mut(&mut shared.gui, args[0]) else { return ok(0) };
            let (class_id, class_name) = (class.id, class.name.clone());
            let slot = match args[1] as i32 {
                -10 => &mut class.background,
                -12 => &mut class.cursor,
                -14 => &mut class.icon,
                // GCLP_HICONSM: the one given, not the one made of hIcon.
                -34 => &mut class.icon_small,
                -24 => &mut class.wndproc,
                -26 => &mut class.style,
                _ => return ok(0),
            };
            let old = std::mem::replace(slot, args[2]);
            if matches!(args[1] as i32, -14 | -34) && old != args[2] {
                // The captions of the class's windows show it (#875).
                for window in shared.gui.windows.iter_mut().filter(|w| w.class_id == class_id && w.class.eq_ignore_ascii_case(&class_name)) {
                    window.nc_dirty = true;
                }
            }
            shared.gui.mark_dirty();
            ok(old)
        }
        // ── Accelerators: ACCEL is fVirt (byte), key, cmd (words) ──
        "CreateAcceleratorTableW" | "CreateAcceleratorTableA" => {
            let bytes = memory.read_bytes_at(whole(0), args[1] as usize * 6).unwrap_or_default();
            let entries: Vec<(u32, u32, u32)> = bytes
                .chunks_exact(6)
                .map(|c| ((c[0] & 0x7F) as u32, u16::from_le_bytes([c[2], c[3]]) as u32, u16::from_le_bytes([c[4], c[5]]) as u32))
                .collect();
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_user_handle();
            shared.gui.accelerators.insert(handle, entries);
            ok(handle)
        }
        // Each component's 8.3 name, or its long name, as the drive has
        // them (#772).
        "GetShortPathNameW" | "GetShortPathNameA" | "GetLongPathNameW" | "GetLongPathNameA" => ok(crate::win32::fileattr::path_name_api(ctx, memory, name, args)),
        // (code, kind[, layout]): in the program's layout, or the one
        // given (#694).
        "MapVirtualKeyA" | "MapVirtualKeyW" | "MapVirtualKeyExW" | "MapVirtualKeyExA" => {
            let hkl = if name.starts_with("MapVirtualKeyEx") && args[2] != 0 { args[2] } else { crate::win32::kbdapi::layout(ctx) };
            ok(crate::win32::kbdapi::map_virtual_key(hkl, args[0], args[1]))
        }
        "GetKeyNameTextW" | "GetKeyNameTextA" => {
            let text = crate::win32::kbdapi::key_name_in(crate::win32::kbdapi::layout(ctx), args[0]).unwrap_or_else(|| key_name((args[0] >> 16) & 0xFF, args[0] & 0x0100_0000 != 0));
            // A German "ü": one character, in the ANSI code page for the A
            // version (#694).
            let units: Vec<u16> = text.encode_utf16().collect();
            let n = units.len().min(args[2].saturating_sub(1) as usize);
            if name.ends_with('W') {
                unicode::write_wide_at(memory, whole(1), &units[..n], true);
            } else {
                let _ = memory.write_bytes_at(whole(1), &[unicode::wide_to_cp(unicode::ACP, &units[..n]).as_slice(), b"\0"].concat());
            }
            ok(n as u32)
        }
        // (The buffer whole.)
        "CharLowerBuffW" | "CharUpperBuffW" => {
            let buffer = whole(0);
            let units: Vec<u16> = (0..u64::from(args[1]))
                .map(|i| memory.read_bytes_at(buffer + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0))
                .map(|u| match char::from_u32(u as u32) {
                    Some(c) if name == "CharLowerBuffW" => c.to_lowercase().next().map(|c| c as u16).unwrap_or(u),
                    Some(c) => c.to_uppercase().next().map(|c| c as u16).unwrap_or(u),
                    None => u,
                })
                .collect();
            unicode::write_wide_at(memory, buffer, &units, false);
            ok(args[1])
        }
        // (attach, to, on). Refused (the same thread twice, one that ended
        // or never was, a detach of threads not attached): FALSE and
        // ERROR_INVALID_PARAMETER, as measured on Windows (#873).
        "AttachThreadInput" => {
            // (A thread that has made no USER call has no queue to
            // attach, either way round: #879.)
            let current = memory.current_thread();
            let queues = !crate::win32::user::no_such_thread(ctx, args[0], current) && !crate::win32::user::no_such_thread(ctx, args[1], current);
            let done = queues && crate::win32::kobj::with(|k| k.attach_input(args[0], args[1], args[2] != 0));
            if !done {
                ctx.shared.borrow_mut().last_error = 87;
            }
            ok(done as u32)
        }
        "RegisterHotKey" | "UnregisterHotKey" => ok(crate::win32::smallapi::hot_key(ctx, memory, name, args)),
        "SetWindowContextHelpId" => ok(1),
        "TrackMouseEvent" => ok(crate::win32::user::track_mouse_event(ctx, memory, whole(0))),
        "GetWindowContextHelpId" => ok(0),
        "ShowCursor" => {
            let shared = ctx.shared.borrow();
            ok(shared.gui.shown.add_cursor_count(if args[0] != 0 { 1 } else { -1 }) as u32)
        }
        "SendNotifyMessageW" | "SendNotifyMessageA" => {
            let target = if name.ends_with('W') { "SendMessageW" } else { "SendMessageA" };
            call(ctx, memory, "USER32.dll", target, &args[..4]);
            ok(1)
        }
        "SendMessageCallbackW" | "SendMessageCallbackA" => {
            ok(crate::win32::user::send_message_callback(ctx, memory, name.ends_with('W'), &args[..6]))
        }
        "CloseWindow" => ok(u32::from(call(ctx, memory, "USER32.dll", "ShowWindow", &[args[0], 6]) != u32::MAX)),
        // (window): a minimized one shown as SW_SHOWNORMAL does, at its
        // normal size even when it was maximized before, and activated;
        // any other window left as it is (a hidden one stays hidden):
        // TRUE, the last error 0 when it was restored, else untouched; no
        // window: ERROR_INVALID_WINDOW_HANDLE (#1852, `api1852.c icon-*`).
        "OpenIcon" => {
            if call(ctx, memory, "USER32.dll", "IsWindow", &[args[0]]) == 0 {
                ctx.shared.borrow_mut().last_error = 1400;
                return ok(0);
            }
            if call(ctx, memory, "USER32.dll", "IsIconic", &[args[0]]) != 0 {
                call(ctx, memory, "USER32.dll", "ShowWindow", &[args[0], 1]);
                ctx.shared.borrow_mut().last_error = 0;
            }
            ok(1)
        }
        "GetComboBoxInfo" => {
            let combo = {
                let shared = ctx.shared.borrow();
                // (Its list window, there from its first message: #861.)
                // (A ComboBoxEx32 answers none, its ComboBox does; nor does
                // a window that is no combo box, #2362.)
                shared.gui.window(args[0]).filter(|w| crate::win32::edit_fonts::is_combo_window(w) && !w.is_control("ComboBoxEx32")).map(|w| (w.width, w.height, w.style, w.control.combo_edit, w.control.combo_list))
            };
            let Some((w, h, style, edit, list)) = combo else { return ok(0) };
            let closed = crate::win32::edit_fonts::combo_closed_height(ctx, args[0]);
            let info = combo_box_info(style, w, h, closed, edit, list);
            // (Version 6's ComboBox of a ComboBoxEx32, #2422.)
            let in_ex = {
                let shared = ctx.shared.borrow();
                let parent = shared.gui.window(args[0]).map_or(0, |w| w.parent);
                shared.gui.window(parent).is_some_and(|p| p.is_control("ComboBoxEx32"))
            };
            let info = if in_ex && crate::win32::theme::themed(ctx) { combo_box_info_v6(info, style, w, h, args[0]) } else { info };
            // (The COMBOBOXINFO whole.)
            let at = whole(1);
            let _ = gdi::write_rect_at(memory, at + 4, info.item);
            let _ = gdi::write_rect_at(memory, at + 20, info.button);
            let _ = memory.write_u32_at(at + 36, info.button_state);
            // hwndCombo, hwndItem, hwndList: handles, 8 bytes each in a
            // 64-bit process (from 40).
            let wide = memory.ptr_size() == 8;
            for (i, handle) in [args[0], info.hwnd_item, info.hwnd_list].iter().enumerate() {
                if wide {
                    let _ = memory.write_u64_at(at + 40 + 8 * i as u64, u64::from(*handle));
                } else {
                    let _ = memory.write_u32_at(at + 40 + 4 * i as u64, *handle);
                }
            }
            ok(1)
        }
        "DrawFrameControl" => {
            let Some(rect) = gdi::read_rect_at(memory, whole(1)) else { return ok(0) };
            draw_frame(ctx, memory, args[0], rect, args[2], args[3]);
            ok(1)
        }
        // ── GDI ──
        "ResetDCW" => ok(args[0]),
        "StartDocW" => ok(0), // printing is not available
        "GetSystemPaletteEntries" => {
            // GetSystemPaletteEntries(dc, start, count, entries)
            let palette = gdi::default_palette();
            if whole(3) == 0 {
                return ok(palette.len() as u32);
            }
            let mut written = 0;
            for (i, colour) in palette.iter().skip(args[1] as usize).take(args[2] as usize).enumerate() {
                let entry = [(colour >> 16) as u8, (colour >> 8) as u8, *colour as u8, 0];
                let _ = memory.write_bytes_at(whole(3) + i as u64 * 4, &entry);
                written += 1;
            }
            ok(written)
        }
        "GetTextMetricsW" => {
            // TEXTMETRICA (56 bytes) to TEXTMETRICW (60): the four
            // character fields become WCHARs.
            // (OTW's own call, with arguments of its own: not the
            // program's whole ones, #2064.)
            let temp = ctx.shared.borrow_mut().heap.alloc(56).unwrap_or(0);
            let own = [u64::from(args[0]), u64::from(temp)];
            let result = crate::win32::x64::as_call(ctx, &own, || call(ctx, memory, "GDI32.dll", "GetTextMetricsA", &[args[0], temp]));
            let a = memory.read_bytes(temp, 56).unwrap_or_else(|| vec![0; 56]);
            free(ctx, temp);
            // (A raster font's in the code page, its last the greatest:
            // `gdi::textmetric_wide_chars`, #1395.)
            let font = {
                let shared = ctx.shared.borrow();
                let attrs = shared.gdi.dcs.get(&args[0]).map(|dc| dc.attrs.clone()).unwrap_or_default();
                shared.gdi.dc_raster(&attrs).font
            };
            let mut w = a[..44].to_vec();
            for c in crate::win32::gdi::textmetric_wide_chars(&font, [a[44], a[45], a[46], a[47]]) {
                w.extend_from_slice(&c.to_le_bytes());
            }
            w.extend_from_slice(&a[48..53]);
            w.resize(60, 0);
            let _ = memory.write_bytes_at(crate::win32::x64::whole_arg(ctx, args, 1), &w);
            ok(result)
        }
        // Metafile files and conversions to EMF are not supported (the bits
        // of one in memory: `wmf`).
        // ── SHELL32 ──
        // (The outs whole.)
        "SHGetMalloc" => ok(crate::win32::x64::as_call(ctx, &[1, whole(0)], || call(ctx, memory, "OLE32.dll", "CoGetMalloc", &[1, args[0]]))),
        "SHGetDesktopFolder" => {
            let desktop = crate::win32::shellfolder::desktop(ctx, memory);
            let _ = memory.write_ptr_at(whole(0), u64::from(desktop));
            ok(0)
        }
        "SHGetDataFromIDListW" => ok(0x8000_4001), // E_NOTIMPL
        "ShellExecuteExW" | "ShellExecuteExA" => {
            // SHELLEXECUTEINFO (process layout): verb, file, parameters; hInstApp.
            let wide = name.ends_with('W');
            // (The structure and its strings and ID list whole: a 64-bit
            // program's may be above 4 GiB, #2080.)
            let read = |memory: &mut dyn GuestMemory, va: u64| if va == 0 { Vec::new() } else if wide { wide_text_at(memory, va) } else { read_cstr_at(memory, va) };
            let info = crate::win32::x64::View::new_at(memory, &crate::win32::x64::SHELLEXECUTEINFO, whole(0));
            let (verb_va, file_va, params_va) = (info.get(memory, 3), info.get(memory, 4), info.get(memory, 5));
            let (verb, file, params) = (read(memory, verb_va), read(memory, file_va), read(memory, params_va));
            let directory_va = info.get(memory, 6);
            let directory = read(memory, directory_va);
            // The file and the folder are paths: UTF-8, whole (#706).
            let path = |memory: &mut dyn GuestMemory, va: u64, bytes: Vec<u8>| match (va, wide) {
                (0, _) => Vec::new(),
                (_, true) => crate::win32::crt::wide_path(&unicode::read_wstr_at(memory, va)),
                (_, false) => crate::win32::crt::path_in(ctx, memory, bytes),
            };
            let (file, directory) = (path(memory, file_va, file), path(memory, directory_va, directory));
            // The parameters too: the program's command line whole (#726).
            let params = path(memory, params_va, params);
            // SEE_MASK_IDLIST (or INVOKEIDLIST) without a file: the item
            // is lpIDList's.
            let mask = info.get32(memory, 1);
            let file = if file.is_empty() && mask & 0x4 != 0 {
                let pidl = info.get(memory, 9);
                // (One with no path, `::`, is not there.)
                Some(crate::win32::shellfolder::pidl_path_at(memory, pidl).map_or_else(|| b"::".to_vec(), String::into_bytes))
            } else {
                (file_va != 0).then_some(file)
            };
            // SEE_MASK_FLAG_NO_UI: a failure is not told in a box.
            let call = crate::win32::shellexec::Call { verb, file, parameters: params, directory, show: info.get32(memory, 7), owner: info.get32(memory, 2), tells: mask & 0x400 == 0 };
            let done = crate::win32::shellexec::execute(ctx, memory, &call);
            info.set(memory, 8, done.value);
            if done.value <= 32 {
                return ok(0);
            }
            // SEE_MASK_NOCLOSEPROCESS: the caller gets the process.
            info.set(memory, 14, if mask & 0x40 != 0 { done.process } else { 0 });
            ok(1)
        }
        "SHFileOperationW" | "SHFileOperationA" => {
            // SHFILEOPSTRUCT (process layout): hwnd, wFunc, pFrom, pTo,
            // fFlags, fAnyOperationsAborted.
            let wide = name.ends_with('W');
            // (The structure and its lists whole, #2080.)
            let op = crate::win32::x64::View::new_at(memory, &crate::win32::x64::SHFILEOPSTRUCT, whole(0));
            let function = op.get32(memory, 1);
            let from_va = op.get(memory, 2);
            let to_va = op.get(memory, 3);
            let from = file_list(ctx, memory, from_va, wide);
            let to = file_list(ctx, memory, to_va, wide);
            let files_only = op.get32(memory, 4) & 0x80 != 0; // FOF_FILESONLY
            let result = file_operation(ctx, function, &from, &to, files_only);
            // fAnyOperationsAborted: at 36 in a 64-bit program's, at 18 in
            // a 32-bit one's, which shellapi.h packs to bytes (#2125).
            let aborted = if memory.ptr_size() == 8 { op.at_whole(5) } else { whole(0) + crate::win32::x64::SHFILEOPSTRUCT32_ABORTED };
            let _ = memory.write_u32_at(aborted, 0);
            ok(result)
        }
        "SHGetImageList" => ok(get_image_list(ctx, memory, args[0], whole(1), whole(2))),
        // (Shell32's plain SHGetFileInfo is SHGetFileInfoA, the same
        // address on Windows: windows-oracle nat2198.c, #2198. Double
        // Commander imports it by that name.)
        "SHGetFileInfoW" | "SHGetFileInfoA" | "SHGetFileInfo" => {
            // SHGetFileInfo(path, attributes, SHFILEINFO*, size, flags):
            // `shfileinfo` (#1920, #1921).
            ok(crate::win32::shfileinfo::get_file_info(ctx, memory, name.ends_with('W'), args, system_image_list))
        }
        "SHGetStockIconInfo" => {
            // SHGetStockIconInfo(siid, flags, SHSTOCKICONINFO*): Qt's message
            // boxes ask for their icon this way. The four message-box icons
            // are the system's (LoadIcon's IDI_*); the rest are not here.
            const SHGSI_SMALLICON: u32 = 0x1;
            const SHGSI_ICON: u32 = 0x100;
            let idi = match args[0] {
                2 => 32512,  // SIID_APPLICATION: IDI_APPLICATION
                23 => 32514, // SIID_HELP: IDI_QUESTION
                77 => 32518, // SIID_SHIELD: IDI_SHIELD
                78 => 32515, // SIID_WARNING: IDI_WARNING
                79 => 32516, // SIID_INFO: IDI_INFORMATION
                80 => 32513, // SIID_ERROR: IDI_ERROR
                _ => return ok(0x8007_0057), // E_INVALIDARG
            };
            // (The SHSTOCKICONINFO whole.)
            let info = whole(2);
            if info == 0 || memory.read_u32_at(info).unwrap_or(0) == 0 {
                return ok(0x8007_0057);
            }
            let icon = if args[1] & SHGSI_ICON != 0 {
                let (lg, sm) = crate::win32::user::system_icon_metrics(ctx, memory);
                let side = if args[1] & SHGSI_SMALLICON != 0 { sm } else { lg };
                crate::win32::user::system_icon_planes::handle(ctx, idi, (side, side), sm, false, false).unwrap_or(0)
            } else {
                0
            };
            // hIcon is pointer-sized: the fields after it move.
            let wide_pointer = memory.ptr_size() == 8;
            let (icon_at, rest) = if wide_pointer { (8, 16) } else { (4, 8) };
            let _ = memory.write_u32_at(info + icon_at, icon);
            if wide_pointer {
                let _ = memory.write_u32_at(info + icon_at + 4, 0);
            }
            // iSysImageIndex (the icon's image in the system image
            // lists), then where the icon is (SHGSI_ICONLOCATION): as on
            // Windows, a resource of imageres.dll by a negative index,
            // which SHDefExtractIcon gives (System.Drawing's
            // SystemIcons.GetStockIcon asks so, #171).
            const SHGSI_SYSICONINDEX: u32 = 0x4000;
            let index = if args[1] & SHGSI_SYSICONINDEX != 0 { system_icon_index(idi) } else { u32::MAX };
            let _ = memory.write_u32_at(info + rest, index);
            let _ = memory.write_u32_at(info + rest + 4, (-(idi as i32)) as u32);
            unicode::write_wide_at(memory, info + rest + 8, &unicode::ansi_to_wide(STOCK_ICON_FILE.as_bytes()), true);
            ok(0)
        }
        // UI Automation: nobody listens, so providers are never asked for
        // and events go nowhere. WinForms calls UiaReturnRawElementProvider
        // (hwnd, 0, 0, NULL) as each control's window goes, to let
        // clients drop its provider (#171): missing, the program ended
        // with an EntryPointNotFoundException as its form closed.
        "UiaClientsAreListening" => ok(0),
        // (type, GUID *): 0 for what it does not know, no GUID included.
        "UiaLookupId" => {
            let guid = if whole(1) == 0 { None } else { memory.read_bytes_at(whole(1), 16) };
            ok(guid.filter(|guid| guid.len() == 16).and_then(|guid| crate::win32::uia_ids::lookup(args[0], &guid)).unwrap_or(0))
        }
        "UiaReturnRawElementProvider" => ok(0),
        "UiaHostProviderFromHwnd" => {
            let _ = memory.write_ptr_at(whole(1), 0);
            ok(0x8000_4001) // E_NOTIMPL
        }
        // (IUnknown **): the process's one reserved object for "this
        // property is mixed over the range" and "not supported", which
        // WPF's TextPatternIdentifiers and AutomationElementIdentifiers
        // ask for as AutomationPeer's static constructor runs (#457).
        // Windows 10.0.26100 (scripts/windows-oracle/wpfuser.cpp): S_OK,
        // the same object every call, a different one for each value.
        "UiaGetReservedMixedAttributeValue" | "UiaGetReservedNotSupportedValue" => {
            if whole(0) == 0 {
                return ok(0x8007_0057); // E_INVALIDARG
            }
            let object = uia_reserved(ctx, memory, usize::from(name == "UiaGetReservedNotSupportedValue"));
            let _ = memory.write_ptr_at(whole(0), u64::from(object));
            ok(if object != 0 { 0 } else { 0x8007_000E }) // E_OUTOFMEMORY
        }
        // The reserved objects: IUnknown, which is all a caller asks of
        // them (Windows' also answer IMarshal, as free-threaded objects:
        // OTW marshals nothing between apartments). Static, so AddRef and
        // Release change nothing and answer 1, as Windows' do.
        "UiaReserved_QueryInterface" => {
            // (The IID and the out whole; the object is OTW's.)
            let iid = memory.read_bytes_at(whole(1), 16).unwrap_or_default();
            if iid == IID_IUNKNOWN {
                let _ = memory.write_ptr_at(whole(2), u64::from(args[0]));
                ok(0)
            } else {
                let _ = memory.write_ptr_at(whole(2), 0);
                ok(0x8000_4002) // E_NOINTERFACE
            }
        }
        "UiaReserved_AddRef" | "UiaReserved_Release" => ok(1),
        "UiaDisconnectAllProviders" | "UiaDisconnectProvider" | "UiaRaiseAutomationEvent" | "UiaRaiseStructureChangedEvent"
        | "UiaRaiseAutomationPropertyChangedEvent" => ok(0),
        "SHDefExtractIconW" | "SHDefExtractIconA" => {
            // (file, index, flags, large, small, sizes: the large one's
            // in the low word, the small one's in the high): the stock
            // icons SHGetStockIconInfo names (imageres.dll, -IDI_*) are
            // the system's; any other file's are its own (#523). S_FALSE
            // when it has no such icon, E_FAIL when it is not there.
            // (The name and the outs whole, #2085.)
            let wide = name == "SHDefExtractIconW";
            let file = if wide { wide_text_at(memory, whole(0)) } else { read_cstr_at(memory, whole(0)) };
            let index = args[1] as i32;
            let (large, small) = (whole(3), whole(4));
            let base = file.rsplit(|&c| c == b'\\' || c == b'/').next().unwrap_or(&file);
            let stock = base.eq_ignore_ascii_case(STOCK_ICON_FILE.as_bytes()) && (32512..=32518).contains(&-index);
            for out in [large, small] {
                if out != 0 {
                    let _ = memory.write_ptr_at(out, 0);
                }
            }
            if stock {
                let (def_lg, def_sm) = crate::win32::user::system_icon_metrics(ctx, memory);
                for (out, asked, def) in [(large, args[5] & 0xFFFF, def_lg), (small, args[5] >> 16, def_sm)] {
                    if out != 0 {
                        let side = if asked == 0 { def } else { asked as i32 };
                        let icon = crate::win32::user::system_icon_planes::handle(ctx, (-index) as u32, (side, side), def_sm, false, false).unwrap_or(0);
                        let _ = memory.write_ptr_at(out, u64::from(icon));
                    }
                }
                return ok(0);
            }
            let source = match icon_file(ctx, memory, &file) {
                Ok(source) => source,
                Err(NoIcons::Missing) => return ok(0x8000_4005), // E_FAIL
                Err(NoIcons::NotIconFile) => return ok(1),       // S_FALSE
            };
            let Some(place) = source.position(index) else { return ok(1) };
            let sizes = [(large, args[5] & 0xFFFF), (small, args[5] >> 16)];
            for (out, size) in sizes {
                if out != 0 {
                    let size = if size == 0 { 32 } else { size as i32 };
                    let handle = source.handle(ctx, memory, place, size).map_or(0, |(handle, _)| handle);
                    let _ = memory.write_ptr_at(out, u64::from(handle));
                }
            }
            ok(0)
        }
        "DragQueryFileW" | "DragQueryFileA" => ok(crate::win32::clipboard::drag_query_file_at(ctx, memory, args[0], args[1], whole(2), args[3], name.ends_with('W'))),
        // (instance, file, index): the icon at the system's size; index
        // -1: how many the file has. A file with none: NULL; one that is
        // no program or icon file: 1, as on Windows.
        "ExtractIconW" | "ExtractIconA" => {
            let file = if name.ends_with('W') { wide_text_at(memory, whole(1)) } else { read_cstr_at(memory, whole(1)) };
            let index = args[2] as i32;
            ok(match icon_file(ctx, memory, &file) {
                Ok(source) if index == -1 => source.count(),
                Ok(source) => source.position(index).and_then(|place| source.handle(ctx, memory, place, 32)).map_or(0, |(handle, _)| handle),
                Err(NoIcons::NotIconFile) => 1,
                Err(NoIcons::Missing) => 0,
            })
        }
        "ExtractIconExW" | "ExtractIconExA" => {
            // (file, index, large*, small*, count): the icons of a program
            // or DLL file, loaded or not (the App Center's programs' icons,
            // #523; WPF gives a window without an icon its program's,
            // #58), or of an .ico file; index -1 with no outputs counts
            // them, a negative index names a group by resource id.
            // (The name and the arrays whole, #2085.)
            let wide = name.ends_with('W');
            let file = if wide { wide_text_at(memory, whole(0)) } else { read_cstr_at(memory, whole(0)) };
            let (index, large, small, count) = (args[1] as i32, whole(2), whole(3), args[4]);
            let source = icon_file(ctx, memory, &file);
            if index == -1 && large == 0 && small == 0 {
                return ok(source.map_or(0, |source| source.count()));
            }
            let source = source.ok();
            let first = source.as_ref().and_then(|source| source.position(index));
            let count = if index < 0 { count.min(1) } else { count.min(0x1_0000) };
            let ptr = memory.ptr_size();
            let mut made = 0;
            for i in 0..count {
                let found = source.as_ref().zip(first).filter(|(source, first)| first + (i as usize) < source.count() as usize);
                let mut any = false;
                for (out, size) in [(large, 32), (small, 16)] {
                    if out != 0 {
                        let handle = found.and_then(|(source, first)| source.handle(ctx, memory, first + i as usize, size)).map_or(0, |(handle, _)| handle);
                        any |= handle != 0;
                        let _ = memory.write_ptr_at(out + u64::from(i * ptr), u64::from(handle));
                    }
                }
                made += any as u32;
            }
            ok(made)
        }
        "PrivateExtractIconsW" | "PrivateExtractIconsA" => {
            // (The name and the arrays whole, #2085.)
            let file = if name.ends_with('W') { wide_text_at(memory, whole(0)) } else { read_cstr_at(memory, whole(0)) };
            ok(private_extract_icons(ctx, memory, &file, args[1] as i32, args[2], whole(4), whole(5), args[6]))
        }
        // (instance, path, &index[, &id]): the file's own icon, else the
        // icon of the program that opens it (its first), else the
        // system's application icon; Windows writes where the icon came
        // from back into the path and index.
        "ExtractAssociatedIconW" | "ExtractAssociatedIconA" | "ExtractAssociatedIconExW" | "ExtractAssociatedIconExA" => {
            // (The path and the index whole, #2085.)
            let wide = name.ends_with('W');
            let (path_at, index_at) = (whole(1), whole(2));
            let path = if wide { wide_text_at(memory, path_at) } else { read_cstr_at(memory, path_at) };
            let index = if index_at != 0 { memory.read_u32_at(index_at).unwrap_or(0) as i32 } else { 0 };
            let own = icon_file(ctx, memory, &path).ok().and_then(|source| source.position(index).and_then(|place| source.handle(ctx, memory, place, 32)));
            if let Some((handle, _)) = own {
                return ok(handle);
            }
            let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
            let text = String::from_utf8_lossy(&path).into_owned();
            let program = crate::win32::assoc::extension(&text)
                .and_then(|ext| crate::win32::assoc::default_handler(&ext, &hkcu))
                .map(|handler| crate::win32::assoc::split_command(&handler.command).0);
            if let Some(program) = program {
                let handle = icon_file(ctx, memory, program.as_bytes()).ok().and_then(|source| source.handle(ctx, memory, 0, 32));
                if let Some((handle, _)) = handle {
                    if wide {
                        unicode::write_wide_at(memory, path_at, &unicode::ansi_to_wide(program.as_bytes()), true);
                    } else {
                        let _ = memory.write_bytes_at(path_at, &[program.as_bytes(), b"\0"].concat());
                    }
                    if index_at != 0 {
                        let _ = memory.write_u32_at(index_at, 0);
                    }
                    return ok(handle);
                }
            }
            ok(call(ctx, memory, "USER32.dll", "LoadIconW", &[0, 32512])) // IDI_APPLICATION
        }
        // ── ADVAPI32 ──
        "IsTextUnicode" => {
            // A byte-order mark, or mostly zero high bytes.
            // (The text and the out whole.)
            let bytes = memory.read_bytes_at(whole(0), (args[1] as usize).min(4096)).unwrap_or_default();
            let unicode = bytes.starts_with(&[0xFF, 0xFE])
                || (bytes.len() >= 2 && {
                    let pairs = bytes.len() / 2;
                    let zero_high = bytes.chunks_exact(2).filter(|c| c[1] == 0 && c[0] != 0).count();
                    zero_high * 4 >= pairs * 3
                });
            if whole(2) != 0 {
                let _ = memory.write_u32_at(whole(2), if unicode { 1 } else { 0 });
            }
            ok(u32::from(unicode))
        }
        _ => crate::win32::dlls::registry::xp_dialog_call(ctx, &mut *memory, name, args),
    }
}

/// What GetComboBoxInfo says (COMBOBOXINFO).
#[derive(Debug, PartialEq, Eq)]
pub struct ComboBoxInfo {
    pub item: Rect,
    pub button: Rect,
    pub button_state: u32,
    pub hwnd_item: u32,
    pub hwnd_list: u32,
}

/// GetComboBoxInfo of a combo box `width` x `height`, its field `closed`
/// high, its edit control `edit` (0: none) and its list window `list`. As
/// Windows says it of one 150 x 24 (#844: Server 2022 and 2025, run
/// 50324295889): the item 3,3 to 130,21 and the button 131,2 to 148,22;
/// a CBS_SIMPLE one's item to 147,21, no button (all zeros,
/// STATE_SYSTEM_INVISIBLE); hwndItem its edit control, none for a
/// CBS_DROPDOWNLIST; hwndList its ComboLBox, dropped or not (#861).
pub fn combo_box_info(style: u32, width: i32, height: i32, closed: i32, edit: u32, list: u32) -> ComboBoxInfo {
    const CBS_SIMPLE: u32 = 1;
    let simple = style & 3 == CBS_SIMPLE;
    let bottom = if simple { closed.min(height) } else { height };
    ComboBoxInfo {
        item: Rect::new(3, 3, if simple { width - 3 } else { width - 20 }, bottom - 3),
        button: if simple { Rect::new(0, 0, 0, 0) } else { Rect::new(width - 19, 2, width - 2, height - 2) },
        button_state: if simple { 0x8000 } else { 0 },
        hwnd_item: edit,
        hwnd_list: list,
    }
}

/// What comctl32 version 6's ComboBox says where 5.82's says `info`, as
/// measured of the one a ComboBoxEx32 holds (#2422, cbex2362.c, run
/// 51935443477; 246 x 22: button 230,1 to 245,21): the button from 16 to
/// 1 left of its right edge, a pixel inside its top and bottom, and the
/// ComboBox `hwnd` itself the item's window where it has no edit
/// control; a CBS_SIMPLE one's button 1,1 to -1,-1.
pub fn combo_box_info_v6(info: ComboBoxInfo, style: u32, width: i32, height: i32, hwnd: u32) -> ComboBoxInfo {
    if style & 3 == 1 {
        return ComboBoxInfo { button: Rect::new(1, 1, -1, -1), ..info };
    }
    ComboBoxInfo { button: Rect::new(width - 16, 1, width - 1, height - 1), hwnd_item: if info.hwnd_item == 0 { hwnd } else { info.hwnd_item }, ..info }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::read_cstr;

    /// GetComboBoxInfo's rectangles and windows as Windows says them of
    /// a combo box 150 x 24 (#844, run 50324295889).
    #[test]
    fn combo_box_info_is_windows() {
        let drop = combo_box_info(2, 150, 24, 24, 0x22, 0x30);
        assert_eq!((drop.item, drop.button, drop.button_state), (Rect::new(3, 3, 130, 21), Rect::new(131, 2, 148, 22), 0));
        assert_eq!((drop.hwnd_item, drop.hwnd_list), (0x22, 0x30), "its edit and its list (#861)");
        let list = combo_box_info(3, 150, 24, 24, 0, 0x30);
        assert_eq!((list.item, list.hwnd_item, list.hwnd_list), (Rect::new(3, 3, 130, 21), 0, 0x30), "a drop-down list has no item window");
        let simple = combo_box_info(1, 150, 120, 24, 0x22, 0x30);
        assert_eq!((simple.item, simple.button, simple.button_state), (Rect::new(3, 3, 147, 21), Rect::new(0, 0, 0, 0), 0x8000), "no button");
    }

    /// Version 6's of a ComboBoxEx32's ComboBox, 246 x 22 (#2422, run
    /// 51935443477): button 230,1 15x20 and itself as hwndItem; a
    /// CBS_SIMPLE one's button 1,1 -2x-2 and its edit.
    #[test]
    fn combo_box_info_of_version_6_is_windows() {
        let list = combo_box_info_v6(combo_box_info(3, 246, 22, 22, 0, 0x30), 3, 246, 22, 0x44);
        assert_eq!((list.item, list.button, list.button_state, list.hwnd_item, list.hwnd_list), (Rect::new(3, 3, 226, 19), Rect::new(230, 1, 245, 21), 0, 0x44, 0x30));
        let simple = combo_box_info_v6(combo_box_info(1, 246, 120, 22, 0x22, 0x30), 1, 246, 120, 0x44);
        assert_eq!((simple.item, simple.button, simple.button_state, simple.hwnd_item), (Rect::new(3, 3, 243, 19), Rect::new(1, 1, -1, -1), 0x8000, 0x22));
    }

    #[test]
    fn keys_map_between_codes_and_names() {
        assert_eq!(scan_of(0x41), 0x1E);
        assert_eq!(vk_of(0x1E), 0x41);
        assert_eq!(key_name(0x1E, false), "A");
        assert_eq!(key_name(0x3B, false), "F1");
        assert_eq!(key_name(0x53, true), "Delete");
        assert_eq!(key_name(0x53, false), "Num Del");
        assert_eq!(key_name(0x52, false), "Num 0");
        for &(vk, scan, _) in KEYS {
            if vk_of(scan) == vk {
                assert_eq!(scan_of(vk), scan);
            }
        }
        // The keypad's decimal key (VK_DECIMAL with Num Lock on) carries
        // its scan code in key messages; the scan code still means Delete.
        assert_eq!(scan_of(0x6E), 0x53);
        assert_eq!(vk_of(0x53), 0x2E);
    }

    #[test]
    fn map_virtual_key_and_key_names_are_the_programs_layouts() {
        // #694: a program in German (KBDLANG's checks 28-29).
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        ctx.shared.borrow_mut().gui.keyboard_layout = 0x0407_0407;
        assert_eq!(dispatch(&ctx, &mut memory, "MapVirtualKeyA", &[0x5A, 0]).unwrap().value, 0x15);
        assert_eq!(dispatch(&ctx, &mut memory, "MapVirtualKeyExW", &[0x5A, 0, 0x0409_0409]).unwrap().value, 0x2C, "the layout given");
        assert_eq!(dispatch(&ctx, &mut memory, "MapVirtualKeyExW", &[0x5A, 0, 0]).unwrap().value, 0x15, "none given: the program's");
        assert_eq!(dispatch(&ctx, &mut memory, "GetKeyNameTextA", &[0x1A << 16, 0x4000, 16]).unwrap().value, 1);
        assert_eq!(memory.read_bytes(0x4000, 2), Some(vec![0xFC, 0]), "ü, one ANSI byte");
        assert_eq!(dispatch(&ctx, &mut memory, "GetKeyNameTextW", &[0x1A << 16, 0x4000, 16]).unwrap().value, 1);
        assert_eq!(memory.read_bytes(0x4000, 4), Some(vec![0xFC, 0, 0, 0]));
        assert_eq!(dispatch(&ctx, &mut memory, "GetKeyNameTextA", &[0x3B << 16, 0x4000, 16]).unwrap().value, 2);
        assert_eq!(memory.read_bytes(0x4000, 3), Some(b"F1\0".to_vec()));
    }

    /// #1879: SHGetFileInfo with SHGFI_PIDL names what the ID list is
    /// (WinSCP names its drives by SHGetFileInfo(ParseDisplayName("C:\"),
    /// SHGFI_PIDL | SHGFI_DISPLAYNAME); the list read as a path named
    /// drive C: by two CJK characters), a drive's root by its label and
    /// letter; SHFILEINFO's names follow its pointer-sized hIcon.
    #[test]
    fn shgetfileinfo_names_an_id_list_and_a_drive_as_the_shell_does() {
        const SHGFI_DISPLAYNAME_PIDL: u32 = 0x200 | 0x8;
        const SHGFI_DISPLAYNAME: u32 = 0x200;
        // (A file that is not there is no answer from the disk, #2037: the
        // drive of this test has the one it names.)
        let drive = crate::win32::crt::TestDir::drive("xp1879");
        std::fs::create_dir_all(drive.join("Temp")).unwrap();
        std::fs::write(drive.join("Temp").join("notes.txt"), b"x").unwrap();
        for ptr in [4u32, 8] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(ptr);
            let names = 0x6000 + 8 + ptr;
            let wide_name = |memory: &mut crate::win32::nt6::testing::Sparse| String::from_utf16_lossy(&unicode::read_wstr(memory, names));
            for (at, path) in [(0x1000, "C:\\"), (0x1400, "C:\\Temp\\notes.txt")] {
                unicode::write_wide(&mut memory, at, &unicode::ansi_to_wide(path.as_bytes()), true);
            }
            memory.write_bytes(0x1800, b"C:\\\0").unwrap();
            let drive = crate::win32::shell::dispatch(&ctx, &mut memory, "ILCreateFromPathW", &[0x1000]).unwrap().value;
            let file = crate::win32::shell::dispatch(&ctx, &mut memory, "ILCreateFromPathW", &[0x1400]).unwrap().value;
            assert_ne!((drive, file), (0, 0));
            // (A file without the `.txt` Windows hides, #2067.)
            for (source, flags, want) in [(drive, SHGFI_DISPLAYNAME_PIDL, "OTW (C:)"), (file, SHGFI_DISPLAYNAME_PIDL, "notes"), (0x1000, SHGFI_DISPLAYNAME, "OTW (C:)"), (0x1400, SHGFI_DISPLAYNAME, "notes")] {
                assert_eq!(dispatch(&ctx, &mut memory, "SHGetFileInfoW", &[source, 0, 0x6000, 700, flags]).unwrap().value, 1);
                assert_eq!(wide_name(&mut memory), want, "{ptr}-bit pointers, {source:#x}");
            }
            assert_eq!(dispatch(&ctx, &mut memory, "SHGetFileInfoA", &[drive, 0, 0x6000, 352, SHGFI_DISPLAYNAME_PIDL]).unwrap().value, 1);
            assert_eq!(read_cstr(&mut memory, names), b"OTW (C:)");
            assert_eq!(dispatch(&ctx, &mut memory, "SHGetFileInfoA", &[0x1800, 0, 0x6000, 352, SHGFI_DISPLAYNAME]).unwrap().value, 1);
            assert_eq!(read_cstr(&mut memory, names), b"OTW (C:)");
        }
    }

    #[test]
    fn a_file_with_no_icons_gives_none() {
        // WPF's window icon: ExtractIconEx(the program, 0, &large, &small,
        // 1) of a program without icons (#58).
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        unicode::write_wide(&mut memory, 0x4000, &unicode::ansi_to_wide(b"C:\\App\\App.exe"), true);
        memory.write_u64(0x5000, 0xAAAA).unwrap();
        memory.write_u64(0x5008, 0xBBBB).unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconExW", &[0x4000, u32::MAX, 0, 0, 0]).unwrap().value, 0, "no icons");
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconExW", &[0x4000, 0, 0x5000, 0x5008, 1]).unwrap().value, 0);
        assert_eq!((memory.read_u64(0x5000), memory.read_u64(0x5008)), (Some(0), Some(0)));
    }

    /// An icon image's DIB of `bits` (8 or 32) per pixel, every pixel
    /// `rgb`, the AND mask clear: BITMAPINFOHEADER with the height
    /// doubled, a 256-colour palette for 8 bits, the rows, the mask.
    fn icon_dib(side: i32, bits: u16, rgb: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for value in [40u32, side as u32, (side * 2) as u32] {
            out.extend(value.to_le_bytes());
        }
        out.extend(1u16.to_le_bytes());
        out.extend(bits.to_le_bytes());
        out.extend([0u8; 24]);
        let [b, g, r] = [rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8];
        let stride = ((side as usize * bits as usize + 31) / 32) * 4;
        if bits == 8 {
            out.extend([0u8; 4]);
            out.extend([b, g, r, 0]);
            out.extend(vec![0u8; 254 * 4]);
            out.extend(vec![1u8; stride * side as usize]);
        } else {
            for _ in 0..side * side {
                out.extend([b, g, r, 0xFF]);
            }
        }
        out.extend(vec![0u8; ((side as usize + 31) / 32) * 4 * side as usize]);
        out
    }

    /// GRPICONDIR of (side, bits, RT_ICON id) entries.
    fn icon_group(images: &[(i32, u16, u16, usize)]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, 0];
        out.extend((images.len() as u16).to_le_bytes());
        for &(side, bits, id, size) in images {
            out.extend([side as u8, side as u8, 0, 0]);
            out.extend(1u16.to_le_bytes());
            out.extend(bits.to_le_bytes());
            out.extend((size as u32).to_le_bytes());
            out.extend(id.to_le_bytes());
        }
        out
    }

    /// A program file with two icon groups, as a real one keeps them:
    /// group 1 with 16 (8-bit), 32 (32-bit), 32 (8-bit) and 48 (32-bit)
    /// pixel images, group 7 with one 16-pixel image. Each image is one
    /// colour: 0x0000II for RT_ICON id II.
    pub(super) fn program_with_icons(is64: bool) -> Vec<u8> {
        let images = [(16, 8u16, 1u16), (32, 32, 2), (32, 8, 3), (48, 32, 4), (16, 32, 5)];
        let mut resources: Vec<(u32, u32, Vec<u8>)> = images.iter().map(|&(side, bits, id)| (3, id as u32, icon_dib(side, bits, id as u32))).collect();
        let entry = |index: usize| (images[index].0, images[index].1, images[index].2, resources[index].2.len());
        let first = icon_group(&[entry(0), entry(1), entry(2), entry(3)]);
        let second = icon_group(&[entry(4)]);
        resources.push((14, 1, first));
        resources.push((14, 7, second));
        crate::kernel::resources::testing::image_with(is64, &resources)
    }

    /// The colour an icon handle shows at `size` (all its pixels are one).
    pub(super) fn icon_colour(ctx: &ApiContext, handle: u32, size: i32) -> (i32, Option<u32>) {
        let icon = ctx.shared.borrow().gui.icons.get(&handle).cloned().expect("an icon handle");
        let image = if size > 16 { icon.large } else { icon.small };
        let first = image.pixels[0];
        assert!(image.pixels.iter().all(|&p| p == first), "one colour");
        (image.width, first)
    }

    #[test]
    fn extract_icon_ex_reads_a_program_file_that_is_not_loaded() {
        // The App Center's Updates page: ExtractIconExW(DisplayIcon's
        // file, 0, &large, NULL, 1) of a program the process has not
        // loaded (#523).
        let root = crate::win32::crt::TestDir::drive("extract-icon-ex").kept();
        std::fs::create_dir_all(root.join("Apps")).unwrap();
        std::fs::write(root.join("Apps").join("app.exe"), program_with_icons(true)).unwrap();
        std::fs::write(root.join("Apps").join("app32.dll"), program_with_icons(false)).unwrap();
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        for file in ["C:\\Apps\\app.exe", "C:\\Apps\\app32.dll"] {
            unicode::write_wide(&mut memory, 0x4000, &unicode::ansi_to_wide(file.as_bytes()), true);
            let extract = |memory: &mut crate::win32::nt6::testing::Sparse, args: &[u32]| dispatch(&ctx, memory, "ExtractIconExW", args).unwrap().value;
            assert_eq!(extract(&mut memory, &[0x4000, u32::MAX, 0, 0, 0]), 2, "two groups");
            // Group 0 at the system's sizes: the 32-bit 32-pixel image
            // before the 8-bit one; the 16-pixel one for the small icon.
            assert_eq!(extract(&mut memory, &[0x4000, 0, 0x5000, 0x5008, 1]), 1);
            let (large, small) = (memory.read_u64(0x5000).unwrap() as u32, memory.read_u64(0x5008).unwrap() as u32);
            assert_eq!(icon_colour(&ctx, large, 32), (32, Some(2)), "{file}");
            assert_eq!(icon_colour(&ctx, small, 16), (16, Some(1)));
            // Both groups from 0; one by its resource id (-7).
            assert_eq!(extract(&mut memory, &[0x4000, 0, 0x5000, 0, 2]), 2);
            assert_eq!(icon_colour(&ctx, memory.read_u64(0x5008).unwrap() as u32, 32), (32, Some(5)), "the second group's only image, scaled");
            assert_eq!(extract(&mut memory, &[0x4000, (-7i32) as u32, 0, 0x5010, 1]), 1);
            assert_eq!(icon_colour(&ctx, memory.read_u64(0x5010).unwrap() as u32, 16), (16, Some(5)));
            // Past the last group, an id not there: none, a null handle.
            memory.write_u64(0x5000, 0xAAAA).unwrap();
            assert_eq!(extract(&mut memory, &[0x4000, 2, 0x5000, 0, 1]), 0);
            assert_eq!(memory.read_u64(0x5000), Some(0));
            assert_eq!(extract(&mut memory, &[0x4000, (-3i32) as u32, 0x5000, 0, 1]), 0);
        }
        // The ANSI one, and ExtractIcon: the icon, or how many with -1.
        memory.write_bytes(0x4400, b"C:\\Apps\\app.exe\0").unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconExA", &[0x4400, u32::MAX, 0, 0, 0]).unwrap().value, 2);
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconA", &[0, 0x4400, u32::MAX]).unwrap().value, 2);
        let icon = dispatch(&ctx, &mut memory, "ExtractIconA", &[0, 0x4400, 1]).unwrap().value;
        assert_eq!(icon_colour(&ctx, icon, 32), (32, Some(5)));
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconA", &[0, 0x4400, 2]).unwrap().value, 0, "no third group");
    }

    #[test]
    fn an_ico_file_and_files_without_icons() {
        let root = crate::win32::crt::TestDir::drive("extract-icon-ico").kept();
        // An .ico file: ICONDIR, two ICONDIRENTRYs (bit counts left 0, as
        // many files leave them), the images.
        let images = [icon_dib(16, 32, 0x11), icon_dib(32, 32, 0x22)];
        let mut ico = vec![0, 0, 1, 0, 2, 0];
        let mut offset = 6 + 16 * images.len();
        for (image, side) in images.iter().zip([16u8, 32]) {
            ico.extend([side, side, 0, 0, 1, 0, 0, 0]);
            ico.extend((image.len() as u32).to_le_bytes());
            ico.extend((offset as u32).to_le_bytes());
            offset += image.len();
        }
        for image in &images {
            ico.extend(image);
        }
        std::fs::write(root.join("app.ico"), ico).unwrap();
        std::fs::write(root.join("notes.txt"), b"no icons here").unwrap();
        std::fs::write(root.join("plain.exe"), crate::kernel::resources::testing::image_with(true, &[])).unwrap();
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let path = |memory: &mut crate::win32::nt6::testing::Sparse, file: &str| unicode::write_wide(memory, 0x4000, &unicode::ansi_to_wide(file.as_bytes()), true);
        path(&mut memory, "C:\\app.ico");
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconExW", &[0x4000, u32::MAX, 0, 0, 0]).unwrap().value, 1);
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconExW", &[0x4000, 0, 0x5000, 0x5008, 1]).unwrap().value, 1);
        assert_eq!(icon_colour(&ctx, memory.read_u64(0x5000).unwrap() as u32, 32), (32, Some(0x22)));
        assert_eq!(icon_colour(&ctx, memory.read_u64(0x5008).unwrap() as u32, 16), (16, Some(0x11)));
        // A file that is no program or icon file: ExtractIcon's 1; one
        // that has no icons: none; one not there: none, PrivateExtract
        // Icons' 0xFFFFFFFF, SHDefExtractIcon's E_FAIL.
        path(&mut memory, "C:\\notes.txt");
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconW", &[0, 0x4000, 0]).unwrap().value, 1);
        assert_eq!(dispatch(&ctx, &mut memory, "PrivateExtractIconsW", &[0x4000, 0, 32, 32, 0x5000, 0, 1, 0]).unwrap().value, 0);
        path(&mut memory, "C:\\plain.exe");
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconExW", &[0x4000, u32::MAX, 0, 0, 0]).unwrap().value, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconW", &[0, 0x4000, 0]).unwrap().value, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "SHDefExtractIconW", &[0x4000, 0, 0, 0x5000, 0, 32]).unwrap().value, 1, "S_FALSE");
        path(&mut memory, "C:\\none.exe");
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconExW", &[0x4000, u32::MAX, 0, 0, 0]).unwrap().value, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "ExtractIconW", &[0, 0x4000, 0]).unwrap().value, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "PrivateExtractIconsW", &[0x4000, 0, 32, 32, 0x5000, 0, 1, 0]).unwrap().value, u32::MAX);
        assert_eq!(dispatch(&ctx, &mut memory, "SHDefExtractIconW", &[0x4000, 0, 0, 0x5000, 0, 32]).unwrap().value, 0x8000_4005);
    }

    #[test]
    fn private_extract_icons_and_sh_def_extract_icon_give_the_sizes_asked_for() {
        let root = crate::win32::crt::TestDir::drive("private-extract-icons").kept();
        std::fs::write(root.join("app.exe"), program_with_icons(true)).unwrap();
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        unicode::write_wide(&mut memory, 0x4000, &unicode::ansi_to_wide(b"C:\\app.exe"), true);
        let private = |memory: &mut crate::win32::nt6::testing::Sparse, cx: u32, count: u32| dispatch(&ctx, memory, "PrivateExtractIconsW", &[0x4000, 0, cx, cx, 0x5000, 0x5100, count, 0]).unwrap().value;
        // No handles asked for: how many groups.
        assert_eq!(dispatch(&ctx, &mut memory, "PrivateExtractIconsW", &[0x4000, 0, 32, 32, 0, 0, 0, 0]).unwrap().value, 2);
        // 48 pixels: the 48-pixel image, its RT_ICON id 4.
        assert_eq!(private(&mut memory, 48, 1), 1);
        assert_eq!(icon_colour(&ctx, memory.read_u64(0x5000).unwrap() as u32, 48), (48, Some(4)));
        assert_eq!(memory.read_u32(0x5100), Some(4));
        // As far from 32 as from 48: the larger, scaled down. As far from
        // 16 as from 32: the same.
        assert_eq!(private(&mut memory, 40, 1), 1);
        assert_eq!((icon_colour(&ctx, memory.read_u64(0x5000).unwrap() as u32, 40), memory.read_u32(0x5100)), ((40, Some(4)), Some(4)));
        assert_eq!(private(&mut memory, 24, 1), 1);
        assert_eq!(memory.read_u32(0x5100), Some(2), "the 32-bit 32-pixel image");
        // Two sizes (low word, high word): two handles a group.
        assert_eq!(private(&mut memory, 48 | 16 << 16, 4), 4);
        let ids: Vec<u32> = (0..4).map(|i| memory.read_u32(0x5100 + i * 4).unwrap()).collect();
        assert_eq!(ids, [4, 1, 5, 5]);
        assert_eq!(icon_colour(&ctx, memory.read_u64(0x5008).unwrap() as u32, 16), (16, Some(1)));
        // SHDefExtractIcon: large in the low word, small in the high.
        assert_eq!(dispatch(&ctx, &mut memory, "SHDefExtractIconW", &[0x4000, 0, 0, 0x5200, 0x5208, 48 | 16 << 16]).unwrap().value, 0);
        assert_eq!(icon_colour(&ctx, memory.read_u64(0x5200).unwrap() as u32, 48), (48, Some(4)));
        assert_eq!(icon_colour(&ctx, memory.read_u64(0x5208).unwrap() as u32, 16), (16, Some(1)));
        assert_eq!(dispatch(&ctx, &mut memory, "SHDefExtractIconW", &[0x4000, (-7i32) as u32, 0, 0x5200, 0, 32]).unwrap().value, 0);
        assert_eq!(icon_colour(&ctx, memory.read_u64(0x5200).unwrap() as u32, 32), (32, Some(5)));
        assert_eq!(dispatch(&ctx, &mut memory, "SHDefExtractIconW", &[0x4000, 9, 0, 0x5200, 0, 32]).unwrap().value, 1, "S_FALSE: no such icon");
        assert_eq!(memory.read_u64(0x5200), Some(0));
        // ExtractAssociatedIcon: the file's own icon.
        memory.write_u32(0x5300, 1).unwrap();
        let icon = dispatch(&ctx, &mut memory, "ExtractAssociatedIconW", &[0, 0x4000, 0x5300]).unwrap().value;
        assert_eq!(icon_colour(&ctx, icon, 32), (32, Some(5)));
        // A file with no icons and nothing that opens it: the system's
        // application icon.
        unicode::write_wide(&mut memory, 0x4000, &unicode::ansi_to_wide(b"C:\\thing.unknownext"), true);
        assert_ne!(dispatch(&ctx, &mut memory, "ExtractAssociatedIconW", &[0, 0x4000, 0x5300]).unwrap().value, 0);
    }

    #[test]
    fn ui_automation_has_no_clients_and_takes_providers_back() {
        // WinForms' controls, their windows going (#171).
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        assert_eq!(dispatch(&ctx, &mut memory, "UiaReturnRawElementProvider", &[0x10, 0, 0, 0]).unwrap().value, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "UiaClientsAreListening", &[]).unwrap().value, 0);
        memory.write_u32(0x5000, 0xAAAA).unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "UiaHostProviderFromHwnd", &[0x10, 0x5000]).unwrap().value, 0x8000_4001);
        assert_eq!(memory.read_u32(0x5000), Some(0));
        let x64 = |name: &str| crate::win32::x64::arg_count(&ctx, "UIAutomationCore.dll", &ImportName::ByName(name.into())).is_some();
        assert!(x64("UiaReturnRawElementProvider") && x64("UiaClientsAreListening"), "GetProcAddress finds them");
    }

    #[test]
    fn ui_automation_reserved_values_are_one_iunknown_each() {
        // WPF's AutomationPeer's static constructor (#457). Windows
        // 10.0.26100 (scripts/windows-oracle/wpfuser.cpp): S_OK and the
        // same object on every call; the two values are different
        // objects; QueryInterface(IUnknown) gives the object back, another
        // interface E_NOINTERFACE and a null pointer; AddRef and Release
        // answer 1.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        let get = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str| {
            memory.write_u64(0x5000, 0xAAAA).unwrap();
            assert_eq!(call(memory, name, &[0x5000]), 0, "{name}");
            memory.read_u64(0x5000).unwrap() as u32
        };
        let mixed = get(&mut memory, "UiaGetReservedMixedAttributeValue");
        let unsupported = get(&mut memory, "UiaGetReservedNotSupportedValue");
        assert!(mixed != 0 && unsupported != 0 && mixed != unsupported);
        assert_eq!(get(&mut memory, "UiaGetReservedMixedAttributeValue"), mixed);
        assert_eq!(get(&mut memory, "UiaGetReservedNotSupportedValue"), unsupported);
        assert_eq!(call(&mut memory, "UiaGetReservedMixedAttributeValue", &[0]), 0x8007_0057);
        memory.write_bytes(0x6000, &IID_IUNKNOWN).unwrap();
        let mut idispatch = IID_IUNKNOWN;
        idispatch[0] = 4;
        memory.write_bytes(0x6010, &idispatch).unwrap();
        assert_eq!(call(&mut memory, "UiaReserved_QueryInterface", &[mixed, 0x6000, 0x5008]), 0);
        assert_eq!(memory.read_u64(0x5008), Some(u64::from(mixed)));
        assert_eq!(call(&mut memory, "UiaReserved_QueryInterface", &[mixed, 0x6010, 0x5008]), 0x8000_4002);
        assert_eq!(memory.read_u64(0x5008), Some(0));
        assert_eq!(call(&mut memory, "UiaReserved_AddRef", &[mixed]), 1);
        assert_eq!(call(&mut memory, "UiaReserved_Release", &[mixed]), 1);
        assert_eq!(call(&mut memory, "UiaReserved_Release", &[mixed]), 1);
        let x64 = |name: &str| crate::win32::x64::arg_count(&ctx, "UIAutomationCore.dll", &ImportName::ByName(name.into()));
        assert_eq!(x64("UiaGetReservedMixedAttributeValue"), Some(1), "GetProcAddress finds it");
        assert_eq!(x64("UiaGetReservedNotSupportedValue"), Some(1));
        assert_eq!(x64("UiaReserved_QueryInterface"), Some(3));
        assert!(crate::win32::entry_points().iter().any(|(dll, name)| dll == "UIAutomationCore.dll" && name == "UiaReserved_Release"));
    }

    #[test]
    fn stock_icons_of_message_boxes_come_from_the_system_icons() {
        // Qt 6's QMessageBox asks SHGetStockIconInfo(SIID_HELP, SHGSI_ICON |
        // SHGSI_LARGEICON) for "Save file?" (64-bit: hIcon at offset 8).
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let info = 0x5000;
        let _ = memory.write_u32(info, 0x218);
        assert_eq!(dispatch(&ctx, &mut memory, "SHGetStockIconInfo", &[23, 0x100, info]).unwrap().value, 0);
        let icon = memory.read_u32(info + 8).unwrap();
        assert_ne!(icon, 0);
        assert_eq!(memory.read_u32(info + 16), Some(u32::MAX));
        // Where it is: imageres.dll, the icon by its negative id, which
        // SHDefExtractIcon gives (System.Drawing's SystemIcons, #171).
        assert_eq!(memory.read_u32(info + 20), Some((-32514i32) as u32));
        let path = String::from_utf16_lossy(&unicode::read_wstr(&mut memory, info + 24));
        assert_eq!(path, "imageres.dll");
        let (large, small) = (0x6100, 0x6108);
        assert_eq!(dispatch(&ctx, &mut memory, "SHDefExtractIconW", &[info + 24, (-32514i32) as u32, 0, large, small, 0x0010_0020]).unwrap().value, 0);
        assert_ne!(memory.read_u32(large), Some(0));
        assert_ne!(memory.read_u32(small), Some(0));
        memory.write_bytes(0x6200, &[b'x', 0, 0, 0]).unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "SHDefExtractIconW", &[0x6200, 0, 0, large, 0, 32]).unwrap().value, 0x8000_4005, "no icons of other files");
        assert_eq!(memory.read_u32(large), Some(0));
        // An icon OTW does not have, or no cbSize: E_INVALIDARG.
        assert_eq!(dispatch(&ctx, &mut memory, "SHGetStockIconInfo", &[3, 0x100, info]).unwrap().value, 0x8007_0057);
        assert_eq!(dispatch(&ctx, &mut memory, "SHGetStockIconInfo", &[23, 0x100, 0x6000]).unwrap().value, 0x8007_0057);
    }
}


#[cfg(test)]
#[path = "xp_user_open_icon_tests.rs"]
mod open_icon_tests;
#[cfg(test)]
#[path = "xp_user_high_tests.rs"]
mod high_tests;
#[cfg(test)]
#[path = "xp_user_icon_high_tests.rs"]
mod icon_high_tests;
#[cfg(test)]
#[path = "xp_user_fileop_tests.rs"]
mod fileop_tests;
#[cfg(test)]
#[path = "xp_user_icon_missing_tests.rs"]
mod icon_missing_tests;
