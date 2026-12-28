//! DllGetVersion and RegisterClassNameW: which COMCTL32 a process has.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::version_6;
use crate::win32::{unicode, user, ApiContext, GuestMemory, GuestMemoryAt};

const E_INVALIDARG: u64 = 0xFFFF_FFFF_8007_0057;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// The sizes of DLLVERSIONINFO and DLLVERSIONINFO2.
const INFO: u32 = 20;
const INFO2: u32 = 32;
/// DLLVER_PLATFORM_NT.
const PLATFORM_NT: u32 = 2;
/// The build and the last number of Windows Server 2025's (cc2263.c "misc").
const BUILD: u32 = 10586;
const LAST: [u32; 2] = [0x805C, 0x8370];

/// The window classes the DLL has in both versions, and those version 6
/// alone has of its own (version 5's Button is USER32's).
const CLASSES: [&str; 19] = [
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
    "msctls_hotkey32",
    "SysAnimate32",
    "SysIPAddress32",
    "SysPager",
    "NativeFontCtl",
];
const VERSION_6_CLASSES: [&str; 9] = ["SysLink", "Button", "Edit", "Static", "ListBox", "ComboBox", "ComboLBox", "ScrollBar", "DropDown"];

/// DllGetVersion(&info): 5.82 or 6.16; the 64-bit number for a
/// DLLVERSIONINFO2; any other size is refused, nothing written.
fn dll_get_version(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u64) -> u64 {
    let size = if info == 0 { 0 } else { memory.read_u32_at(info).unwrap_or(0) };
    if size != INFO && size != INFO2 {
        return E_INVALIDARG;
    }
    let (major, minor, last) = if version_6(ctx) { (6, 16, LAST[1]) } else { (5, 82, LAST[0]) };
    let mut fields = vec![major, minor, BUILD, PLATFORM_NT];
    if size == INFO2 {
        // (dwFlags, then ullVersion.)
        fields.extend([0, BUILD << 16 | last, major << 16 | minor]);
    }
    let bytes: Vec<u8> = fields.into_iter().flat_map(u32::to_le_bytes).collect();
    let _ = memory.write_bytes_at(info + 4, &bytes);
    0
}

/// RegisterClassNameW(name): whether the class is the DLL's (and OTW has
/// it); USER32 asks a side by side DLL so for its classes.
fn register_class_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: u64) -> bool {
    if name == 0 {
        ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
        return false;
    }
    let name = String::from_utf16_lossy(&unicode::read_wstr_at(memory, name));
    let own = |classes: &[&str]| classes.iter().any(|class| class.eq_ignore_ascii_case(&name));
    if !own(&CLASSES) && !(version_6(ctx) && own(&VERSION_6_CLASSES)) {
        return false;
    }
    user::ensure_builtin_classes(ctx);
    let there = ctx.shared.borrow().gui.classes.iter().any(|class| class.name.eq_ignore_ascii_case(&name));
    there
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "DllGetVersion" => dll_get_version(ctx, memory, a[0]),
        "RegisterClassNameW" => u64::from(register_class_name(ctx, memory, a[0])),
        _ => return None,
    })
}
