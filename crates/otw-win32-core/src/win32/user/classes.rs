//! Window classes, the built-in classes and finding windows by class and title.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Window lifecycle ─────────────────────────────────────────────────────

/// Register the built-in control classes once per process.
/// LOGFONTA of the system's fonts as Windows has had them since Vista:
/// Segoe UI 9 (an em of 12 pixels at 96 dpi), regular — the caption,
/// small caption, menu, status, message and icon title fonts alike
/// (Selawik stands in for Segoe UI). Dialogs take their template's font
/// (`controls::create_dialog_from`), as Windows' DS_SETFONT ones do.
pub(super) fn system_logfont() -> Vec<u8> {
    let (face, height) = MESSAGE_FONT;
    let mut font = vec![0u8; 60];
    font[0..4].copy_from_slice(&height.to_le_bytes());
    font[16..20].copy_from_slice(&400u32.to_le_bytes());
    font[28..28 + face.len()].copy_from_slice(face.as_bytes());
    font
}

/// The system's message font (and its caption, menu, status and icon
/// title fonts): face and LOGFONT height, Segoe UI 9 at 96 dpi.
pub const MESSAGE_FONT: (&str, i32) = ("Segoe UI", -12);

/// The common controls COMCTL32 provides; a genuine COMCTL32 registers
/// its own.
pub const COMMON_CONTROL_CLASSES: [&str; 15] = [
    "msctls_progress32",
    "ComboBoxEx32",
    "ToolbarWindow32",
    "msctls_statusbar32",
    "SysListView32",
    "SysTabControl32",
    "SysTreeView32",
    "tooltips_class32",
    "ReBarWindow32",
    "SysHeader32",
    "SysDateTimePick32",
    "SysMonthCal32",
    "msctls_updown32",
    "msctls_trackbar32",
    "SysPager",
];

fn has_genuine_comctl32(ctx: &ApiContext) -> bool {
    ctx.modules
        .borrow()
        .iter()
        .any(|m| m.name.eq_ignore_ascii_case("comctl32.dll"))
}

/// A genuine COMCTL32 is being loaded: drop the subsystem's versions of its
/// classes so that it registers its own.
pub fn yield_common_controls(ctx: &ApiContext) {
    ctx.shared
        .borrow_mut()
        .gui
        .classes
        .retain(|c| c.scope != crate::win32::ClassScope::System || !COMMON_CONTROL_CLASSES.iter().any(|n| c.name.eq_ignore_ascii_case(n)));
}

pub fn ensure_builtin_classes(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    if shared
        .gui
        .classes
        .iter()
        .any(|c| c.scope == crate::win32::ClassScope::System && c.name.eq_ignore_ascii_case("Button"))
    {
        return;
    }
    let builtin = |name: &str| ctx.builtin_proc(name);
    let classes: [(&str, &str, u32, u32); 32] = [
        ("msctls_progress32", "OTW_ProgressProc", 0x08, 16),
        ("ComboBoxEx32", "OTW_ComboBoxExProc", 0x08, 6),
        ("SysTreeView32", "OTW_TreeViewProc", 0x08, 0),
        ("ReBarWindow32", "OTW_RebarProc", 0x08, 0),
        ("tooltips_class32", "OTW_TooltipProc", 0x08, 0),
        ("RICHEDIT", "OTW_RichEditProc", 0x08, 6),
        // RICHED20.DLL's and MSFTEDIT.DLL's classes.
        ("RichEdit20W", "OTW_RichEditProc", 0x08, 6),
        ("RichEdit20A", "OTW_RichEditProc", 0x08, 6),
        ("RICHEDIT50W", "OTW_RichEditProc", 0x08, 6),
        // COMCTL32 6's link control (#960).
        ("SysLink", "OTW_SysLinkProc", 0x08, 16),
        ("OTW_ColorPanel", "OTW_ColorPanelProc", 0x08, 0),
        ("ToolbarWindow32", "OTW_ToolbarProc", 0x08, 0),
        ("msctls_statusbar32", "OTW_StatusProc", 0x08, 0),
        ("SysListView32", "OTW_ListViewProc", 0x08, 0),
        ("SysHeader32", "OTW_HeaderProc", 0x08, 0),
        // The date and time picker and its month calendar (#626).
        ("SysDateTimePick32", "OTW_DateTimeProc", 0x08, 0),
        ("SysMonthCal32", "OTW_MonthCalProc", 0x08, 0),
        // The up-down control (#635): CS_VREDRAW | CS_HREDRAW.
        ("msctls_updown32", "OTW_UpDownProc", 0x3, 0),
        ("SysTabControl32", "OTW_TabProc", 0x08, 0),
        ("Button", "OTW_ButtonProc", 0x0B, 16),
        ("Edit", "OTW_EditProc", 0x08, 6),
        ("Static", "OTW_StaticProc", 0x08, 16),
        ("ListBox", "OTW_ListBoxProc", 0x08, 6),
        ("ComboBox", "OTW_ComboBoxProc", 0x08, 6),
        ("ComboLBox", "OTW_ListBoxProc", 0x08, 6),
        ("ScrollBar", "OTW_ScrollBarProc", 0x0B, 6),
        ("MDIClient", "OTW_MDIClientProc", 0, 0),
        ("#32770", "DefDlgProcA", 0x08, 30),
        ("#32768", "OTW_MenuProc", 0x08, 0),
        // The trackbar (#916), last: the classes before it keep their
        // atoms.
        ("msctls_trackbar32", "OTW_TrackbarProc", 0x08, 0),
        // The default IME windows' (user/ime.rs, #2647).
        ("IME", "DefWindowProcA", 0, 0),
        // The pager control (#2569).
        ("SysPager", "OTW_PagerProc", 0x08, 0),
    ];
    let genuine_comctl32 = has_genuine_comctl32(ctx);
    for (name, proc_name, style, extra) in classes {
        if genuine_comctl32 && COMMON_CONTROL_CLASSES.contains(&name) {
            continue;
        }
        let atom = 0xC000 + shared.gui.classes.len() as u32;
        shared.gui.classes.push(GuestClass {
            name: name.to_owned(),
            wndproc: builtin(proc_name),
            style,
            wnd_extra: extra,
            background: if name == "#32770" {
                SYSBRUSH_BASE + 15 * 4
            } else if name == "MDIClient" {
                // COLOR_APPWORKSPACE + 1, as Windows' (mdi1057, #1057).
                13
            } else {
                0
            },
            // As Windows' own classes: the I-beam over text, else the arrow.
            cursor: builtin_class_cursor(name).handle(),
            atom,
            ..GuestClass::default()
        });
    }
}

/// The built-in class the control procedure `name` is of (None: of none,
/// or of one no code asks for).
fn class_of_proc(name: &str) -> Option<&'static str> {
    Some(match name {
        "OTW_ButtonProc" => "Button",
        "OTW_EditProc" => "Edit",
        "OTW_ListBoxProc" => "ListBox",
        "OTW_ComboBoxProc" => "ComboBox",
        "OTW_ComboBoxExProc" => "ComboBoxEx32",
        "OTW_ScrollBarProc" => "ScrollBar",
        "OTW_ToolbarProc" => "ToolbarWindow32",
        "OTW_RebarProc" => "ReBarWindow32",
        "OTW_StatusProc" => "msctls_statusbar32",
        "OTW_TabProc" => "SysTabControl32",
        "OTW_ListViewProc" => "SysListView32",
        "OTW_HeaderProc" => "SysHeader32",
        "OTW_PagerProc" => "SysPager",
        _ => return None,
    })
}

/// The control procedure `name` has a message of `hwnd`: with the
/// WM_NCCREATE or WM_CREATE of a window of a program's class, which that
/// class hands on, the window is a control of the built-in class
/// (`GuestWindow::control_class`). The class's own procedure says nothing:
/// the Delphi VCL registers its classes with one of its own and keeps the
/// built-in one to call (#2798).
pub fn note_control(ctx: &ApiContext, name: &str, hwnd: u32, msg: u32) {
    if !matches!(msg, WM_NCCREATE | WM_CREATE) {
        return;
    }
    let Some(class) = class_of_proc(name) else { return };
    // (A window of a built-in class is known by its class: `class_id` 0.)
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd).filter(|w| w.class_id != 0 && w.control_class.is_empty()) {
        window.control_class = class;
    }
}

pub(super) const SPI_SETDESKWALLPAPER: u32 = 0x14;
pub(super) const SPI_GETDESKWALLPAPER: u32 = 0x73;

/// The program's user's `HKEY_CURRENT_USER` key path.
fn user_hive(ctx: &ApiContext) -> String {
    ctx.shared.borrow().token.hkcu().join("\\")
}

/// The background on the screen (as the shell showed it), else the
/// user's as kept.
pub(super) fn desk_wallpaper(ctx: &ApiContext) -> crate::win32::wallpaper::Wallpaper {
    crate::win32::wallpaper::current().unwrap_or_else(|| crate::win32::wallpaper::Wallpaper::load(&user_hive(ctx)))
}

/// SPI_SETDESKWALLPAPER: the picture at `path_va` ("" for none; NULL for
/// the default one; SETWALLPAPER_DEFAULT, -1, the user's kept one) is the
/// background; SPIF_UPDATEINIFILE (1) keeps it as the user's. FALSE (and
/// ERROR_FILE_NOT_FOUND) for a picture that is not there or not one OTW
/// reads.
pub(super) fn set_desk_wallpaper(ctx: &ApiContext, memory: &mut dyn GuestMemory, path_va: u64, flags: u32) -> u32 {
    use crate::win32::wallpaper::{self, Wallpaper};
    let hive = user_hive(ctx);
    // (The path whole, #2375; -1 as a 32-bit or a 64-bit program has it.)
    let wallpaper = match path_va {
        0 => Wallpaper::default(),
        0xFFFF_FFFF | u64::MAX => Wallpaper::load(&hive),
        _ => {
            let path = String::from_utf8_lossy(&crate::win32::crt::read_path_at(ctx, memory, path_va)).into_owned();
            let path = path.trim().to_string();
            if !path.is_empty() {
                let readable = crate::win32::crt::host_path_in(ctx, path.as_bytes())
                    .and_then(|host| std::fs::read(host).ok())
                    .is_some_and(|bytes| crate::win32::jpeg::is_jpeg(&bytes) || crate::win32::png::is_png(&bytes) || bytes.starts_with(b"BM"));
                if !readable {
                    ctx.shared.borrow_mut().last_error = 2;
                    return 0;
                }
            }
            Wallpaper { image: path, ..desk_wallpaper(ctx) }
        }
    };
    let keep = flags & 1 != 0;
    if keep {
        wallpaper.save(&hive);
    }
    wallpaper::request(wallpaper, keep);
    1
}

/// The cursor of a built-in control class.
fn builtin_class_cursor(name: &str) -> crate::win32::cursor::Shape {
    use crate::win32::cursor::Shape;
    if name.eq_ignore_ascii_case("Edit") || name.to_ascii_uppercase().starts_with("RICHEDIT") {
        Shape::IBeam
    } else {
        Shape::Arrow
    }
}

/// DefWindowProc's WM_SETCURSOR for a window that is not a child whose
/// parent set the cursor: the class's cursor over the client area, the
/// resize cursors over the sizing borders, the arrow elsewhere. Returns
/// whether it set one (TRUE stops further processing).
pub fn default_set_cursor(gui: &mut GuiState, hwnd: u32, hit: i32) -> bool {
    use crate::win32::cursor::Shape;
    if hit == HTCLIENT {
        let cursor = gui.window(hwnd).and_then(|w| class_of_window(gui, w)).map(|c| c.cursor).unwrap_or(0);
        if cursor == 0 {
            return false;
        }
        gui.shown.set_cursor_handle(cursor);
        return true;
    }
    gui.shown.set_cursor_handle(Shape::for_hit_test(hit).unwrap_or(Shape::Arrow).handle());
    true
}

/// A class named by an atom or by a string at `va`, whole (a 64-bit
/// program's may be above 4 GiB, #2028).
pub(super) fn class_name_from(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> String {
    if va < 0x10000 {
        return class_name_of_atom(ctx, va as u32);
    }
    String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, va)).into_owned()
}

/// The name of the class with atom `va` (the built-in ones included).
pub fn class_name_of_atom(ctx: &ApiContext, va: u32) -> String {
    {
        let shared = ctx.shared.borrow();
        if let Some(class) = shared.gui.classes.iter().find(|c| c.atom == va) {
            return class.name.clone();
        }
        return match va {
            0x80 => "Button".into(),
            0x81 => "Edit".into(),
            0x82 => "Static".into(),
            0x83 => "ListBox".into(),
            0x84 => "ScrollBar".into(),
            0x85 => "ComboBox".into(),
            0x8002 => "#32770".into(),
            _ => format!("#{va}"),
        };
    }
}

/// `FindWindowEx`: the first window, from the top of the z-order, among
/// the children of `parent` (top-level windows when 0) after `after`, with
/// the class and title asked for (any when None).
pub fn find_window(gui: &GuiState, parent: u32, after: u32, class: Option<&str>, title: Option<&str>) -> u32 {
    let mut siblings = gui
        .windows
        .iter()
        .rev()
        // (Not a child still in its WM_NCCREATE, #2797.)
        .filter(|w| if parent == 0 { w.style & WS_CHILD == 0 } else { w.parent == parent && !w.unlinked });
    if after != 0 {
        // Skip up to and including `after`.
        if !siblings.by_ref().any(|w| w.hwnd == after) {
            return 0;
        }
    }
    siblings
        .find(|w| {
            class.is_none_or(|c| w.class.eq_ignore_ascii_case(c)) && title.is_none_or(|t| w.title == t)
        })
        .map(|w| w.hwnd)
        .unwrap_or(0)
}

/// HWND_MESSAGE, the parent of message-only windows.
pub const HWND_MESSAGE: u32 = 0xFFFF_FFFD;

/// `FindWindow` / `FindWindowEx`: the process's own windows first, then,
/// for top-level windows (`parent` 0, or HWND_MESSAGE for message-only
/// ones), every other process's, as Windows looks through the whole
/// desktop: a program's second instance finds the first one's window
/// (Firefox's remote window, #120).
pub fn find_any_window(ctx: &ApiContext, parent: u32, after: u32, class: Option<&str>, title: Option<&str>) -> u32 {
    let (own, me) = {
        let shared = ctx.shared.borrow();
        (find_window(&shared.gui, parent, after, class, title), shared.pid)
    };
    if own != 0 || (parent != 0 && parent != HWND_MESSAGE) {
        return own;
    }
    // After one of its own windows: the others' come below them.
    let after = if after != 0 && ctx.shared.borrow().gui.window(after).is_some() { 0 } else { after };
    crate::win32::kobj::with(|k| k.find_top_level(me, after, parent == HWND_MESSAGE, class, title))
}
