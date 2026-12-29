//! The API surface: argument counts and the entry to the calls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── API surface ──────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(count) = crate::win32::nt6::display::modes_arg_count(name) {
        return Some(count);
    }
    if crate::win32::menu::arg_count(name).is_some() {
        return crate::win32::menu::arg_count(name);
    }
    if crate::win32::controls::arg_count(name).is_some() {
        return crate::win32::controls::arg_count(name);
    }
    if crate::win32::clipboard::arg_count(name).is_some() {
        return crate::win32::clipboard::arg_count(name);
    }
    if let Some(count) = crate::win32::rawinput::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = super::affinity::arg_count(name).or_else(|| super::composition::arg_count(name)) {
        return Some(count);
    }
    Some(match name {
        "GetFocus"
        | "GetActiveWindow"
        | "GetForegroundWindow"
        | "GetCapture"
        | "ReleaseCapture"
        | "GetDesktopWindow"
        | "GetMessagePos"
        | "GetMessageTime"
        | "InSendMessage"
        | "WaitMessage"
        | "GetCursor"
        | "GetDoubleClickTime"
        | "DestroyCaret"
        | "GetKBCodePage" => 0,
        "SetProcessDefaultLayout" | "GetProcessDefaultLayout" => 1,
        "GetMessageA" => 4,
        "PeekMessageA" | "MsgWaitForMultipleObjects" => 5,
        "CreateWindowExA" => 12,
        "TabbedTextOutA" => 8,
        "GetWindowRgn" | "GetWindowRgnBox" => 2,
        "SetWindowRgn" => 3,
        "EnumPropsA" | "EnumPropsW" => 2,
        "EnumPropsExA" | "EnumPropsExW" => 3,
        "DrawTextA" | "SetRect" | "GetTabbedTextExtentA" => 5,
        "DrawTextExA" | "LoadImageA" => 6,
        "MessageBoxA" | "SendMessageA" | "PostMessageA" | "WinHelpA" | "PostThreadMessageA"
        | "CallMsgFilterA" | "SetWindowsHookExA" | "CallNextHookEx" | "SetTimer"
        | "RedrawWindow" | "UnpackDDElParam" | "ReuseDDElParam" => {
            if name == "RedrawWindow" || name == "UnpackDDElParam" {
                4
            } else if name == "ReuseDDElParam" {
                5
            } else if name == "CallMsgFilterA" {
                2
            } else {
                4
            }
        }
        "DefWindowProcA" | "DefMDIChildProcA" | "DefDlgProcA" => 4,
        "OTW_ButtonProc" | "OTW_EditProc" | "OTW_StaticProc" | "OTW_ListBoxProc"
        | "OTW_ComboBoxProc" | "OTW_ScrollBarProc" | "OTW_MDIClientProc" | "OTW_MenuProc"
        | "OTW_ColorPanelProc" | "OTW_RichEditProc" | "OTW_ConsoleProc" | "OTW_OleClipboardProc" | "OTW_AppProc" => 4,
        "DefFrameProcA" | "CallWindowProcA" => 5,
        "CreateMDIWindowA" => 10,
        "RegisterClassA" | "RegisterClassExA" => 1,
        "UnregisterClassA" => 2,
        "GetClassNameA" | "GetWindowTextA" | "GetClassInfoA" | "GetClassInfoExA" => 3,
        "SetWindowLongA"
        | "InvalidateRect"
        | "ChildWindowFromPoint"
        | "RealChildWindowFromPoint"
        | "ValidateRect"
        | "GetUpdateRect"
        | "ScrollWindowEx" => {
            if name == "ValidateRect" {
                2
            } else if name == "ScrollWindowEx" {
                8
            } else {
                3
            }
        }
        "MoveWindow" => 6,
        // (hwnd, POINT by value).
        "DragDetect" => 3,
        "SetWindowPos" => 7,
        "ScrollWindow" => 5,
        "LoadStringA" | "LoadStringW" => 4,
        "GetSystemMetrics"
        | "UpdateWindow"
        | "GetDC"
        | "GetDlgCtrlID"
        | "GetCursorPos"
        | "GetCursorInfo"
        | "PostQuitMessage"
        | "IsIconic"
        | "IsZoomed"
        | "DestroyWindow"
        | "MessageBeep"
        | "GetLastActivePopup"
        | "SetFocus"
        | "SetForegroundWindow"
        | "AllowSetForegroundWindow"
        | "LockSetForegroundWindow"
        | "FlashWindowEx"
        | "SetActiveWindow"
        | "DispatchMessageA"
        | "TranslateMessage"
        | "GetParent"
        | "IsWindow"
        | "IsWindowEnabled"
        | "IsWindowVisible"
        | "IsTopLevelWindow"
        | "GetWindowDC"
        | "GetSysColor"
        | "SetCapture"
        | "BringWindowToTop"
        | "GetWindowTextLengthA"
        | "UnhookWindowsHookEx"
        | "SetMessageQueue"
        | "ReplyMessage"
        | "GetKeyState"
        | "GetAsyncKeyState"
        | "DestroyCursor"
        | "DestroyIcon"
        | "RegisterClipboardFormatA"
        | "CharUpperA"
        | "CharLowerA"
        | "LockWindowUpdate"
        | "GetCaretPos"
        | "ClipCursor"
        | "CharNextA"
        | "RegisterWindowMessageA"
        | "GetTopWindow"
        | "IsRectEmpty"
        | "SetRectEmpty"
        | "GetSysColorBrush"
        | "ShowCaret"
        | "HideCaret"
        | "SetCursor"
        | "GetKeyboardState" => 1,
        "GetWindowLongA"
        | "GetClientRect"
        | "GetWindowRect"
        | "ShowWindow"
        | "EnableWindow"
        | "ReleaseDC"
        | "ScreenToClient"
        | "ClientToScreen"
        | "WindowFromPoint"
        | "GetWindow"
        | "IsChild"
        | "SetParent"
        | "CharPrevA"
        | "LoadCursorA"
        | "LoadIconA"
        | "LoadBitmapA"
        | "GetPropA"
        | "RemovePropA"
        | "SetCursorPos"
        | "CopyRect"
        | "EqualRect"
        | "OemToCharA"
        | "CharToOemA"
        | "CharLowerBuffA"
        | "CharUpperBuffA"
        | "GetWindowPlacement"
        | "SetWindowPlacement"
        | "ShowOwnedPopups"
        | "GetWindowThreadProcessId"
        | "KillTimer"
        | "SetWindowTextA"
        | "FlashWindow"
        | "SetCaretPos" => 2,
        "SetPropA" | "GetDCEx" | "FillRect" | "FrameRect" | "InflateRect" | "IntersectRect"
        | "OffsetRect" | "PtInRect" | "UnionRect" | "SubtractRect" | "DrawFocusRect"
        | "InvertRect" | "wvsprintfA" | "DrawIcon" | "MapWindowPoints" | "CreateCaret"
        | "DrawEdge" => match name {
            "DrawFocusRect" | "InvertRect" => 2,
            "DrawIcon" | "PtInRect" | "OffsetRect" | "InflateRect" | "SetPropA" | "GetDCEx"
            | "FillRect" | "FrameRect" | "IntersectRect" | "UnionRect" | "SubtractRect"
            | "wvsprintfA" => 3,
            "MapWindowPoints" | "CreateCaret" | "DrawEdge" => 4,
            _ => 3,
        },
        "GrayStringA" => 9,
        "DrawStateA" => 10,
        // (buffer, format, ...): cdecl, so as many values as a format
        // may use are read (the caller pops them).
        "wsprintfA" => 2 + WSPRINTF_VALUES,
        "SystemParametersInfoA" => 4,
        "BeginPaint" | "EndPaint" => 2,
        "BeginDeferWindowPos" => 1,
        "DeferWindowPos" => 8,
        "EndDeferWindowPos" => 1,
        "ShowScrollBar" | "EnableScrollBar" | "GetScrollPos" | "SetScrollPos"
        | "GetScrollRange" | "SetScrollRange" | "SetScrollInfo" | "GetScrollInfo" => match name {
            "GetScrollPos" => 2,
            "ShowScrollBar" | "EnableScrollBar" | "GetScrollInfo" => 3,
            "SetScrollPos" | "GetScrollRange" | "SetScrollInfo" => 4,
            _ => 5,
        },
        "AdjustWindowRect" => 3,
        "AdjustWindowRectEx" => 4,
        "TranslateMDISysAccel" => 2,
        "ScrollChildren" => 4,
        "TileWindows" | "CascadeWindows" => 5,
        "TileChildWindows" | "CascadeChildWindows" => 2,
        "ArrangeIconicWindows" => 1,
        "CopyAcceleratorTableA" => 3,
        "EnumWindows" | "EnumChildWindows" | "EnumThreadWindows" => {
            if name == "EnumWindows" {
                2
            } else {
                3
            }
        }
        "FindWindowA" => 2,
        "CreateIconIndirect" | "CreateIcon" => {
            if name == "CreateIcon" {
                7
            } else {
                1
            }
        }
        "CreateCursor" => 7,
        "LoadCursorFromFileA" => 1,
        _ => return None,
    })
}

#[allow(clippy::cognitive_complexity)]
pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    // What other processes SET (#1583).
    follow_session(ctx);
    let outcome = dispatch_call(ctx, memory, name, args, caller);
    // Another process may ask for this one's windows' sizes at any time
    // (Firefox's GPU process sizes a popup's drawing by the popup, #266):
    // a window made, moved, sized, shown or hidden is told at once, not
    // the next time this process looks for messages.
    if outcome.is_some() && name_of(name).is_some_and(changes_geometry) {
        crate::win32::embed::publish(ctx);
    }
    if outcome.is_some() {
        if let Some(name) = name_of(name).filter(|&n| changes_geometry(n) || changes_stacking(n)) {
            stacking_changed(ctx, name, args);
        }
    }
    outcome
}

/// Whether a USER32 call can change the Z order of the top-level windows
/// or what can be activated (besides `changes_geometry`'s), or comes after
/// the desktop changed them (a look for messages).
fn changes_stacking(name: &str) -> bool {
    matches!(
        name,
        "BringWindowToTop"
            | "SetForegroundWindow"
            | "SetActiveWindow"
            | "EnableWindow"
            | "GetMessageA"
            | "GetMessageW"
            | "PeekMessageA"
            | "PeekMessageW"
            | "WaitMessage"
            | "MsgWaitForMultipleObjects"
            | "MsgWaitForMultipleObjectsEx"
    )
}

/// After a call that can change the Z order: the kernel's desktop Z order
/// is told this process's windows (`zorder::publish`, #1846). SetWindowPos
/// to HWND_TOP or HWND_TOPMOST and BringWindowToTop of a top-level window
/// on show bring its program to the front, as far as the program may take
/// the foreground (SetWindowPos' documentation: "the process that owns
/// the window must have SetForegroundWindow permission"); else right
/// under the foreground program (#1858).
fn stacking_changed(ctx: &ApiContext, name: &str, args: &[u32]) {
    const SWP_NOZORDER: u32 = 0x0004;
    const HWND_TOPMOST: u32 = u32::MAX;
    let to_top = match name {
        "SetWindowPos" => args.len() >= 7 && args[6] & SWP_NOZORDER == 0 && (args[1] == 0 || args[1] == HWND_TOPMOST),
        "BringWindowToTop" => !args.is_empty(),
        _ => false,
    };
    crate::win32::zorder::publish(ctx);
    if !to_top {
        return;
    }
    let (pid, shown) = {
        let shared = ctx.shared.borrow();
        let shown = shared.gui.window(args[0]).is_some_and(|w| crate::win32::zorder::stacked(w) && w.visible && !w.minimized);
        (shared.pid, shown)
    };
    // (One that may not: right under the foreground program, as Windows
    // puts it right under the foreground window, notes/zorder1858.md.)
    if shown && !crate::win32::kobj::with(|k| k.may_take_foreground(pid).then(|| k.stack.raise(pid)).is_some()) {
        crate::win32::zorder::raise_under_foreground(pid);
    }
}

/// Whether a USER32 call can change where a window is, its size or
/// whether it shows.
fn changes_geometry(name: &str) -> bool {
    matches!(
        name,
        "CreateWindowExA"
            | "CreateWindowExW"
            | "DestroyWindow"
            | "ShowWindow"
            | "ShowWindowAsync"
            | "SetWindowPos"
            | "MoveWindow"
            | "EndDeferWindowPos"
            | "SetWindowPlacement"
            | "SetWindowLongA"
            | "SetWindowLongW"
            | "SetWindowLongPtrA"
            | "SetWindowLongPtrW"
            | "SetParent"
    )
}

/// A window property's name. A global atom names the same property as its
/// string, read at its whole address (#2028).
pub(super) fn prop_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> String {
    if va < 0x10000 {
        let atom = va.checked_sub(0xC000).and_then(|index| ctx.shared.borrow().global_atoms.get(index as usize).cloned());
        match atom {
            Some(name) => name.to_ascii_lowercase(),
            None => format!("#{va}"),
        }
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, va)).to_ascii_lowercase()
    }
}
