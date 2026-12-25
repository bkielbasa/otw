//! Keyboard layout DLLs of OTW's own making (#2164): KBDUS.DLL, KBDGR.DLL
//! and the others the registry's `Layout File` values name, each
//! exporting `KbdLayerDescriptor`, which gives the layout's tables
//! (KBDTABLES) built from OTW's layouts (`kbdlayout`); and the registry
//! keys that name them.
//!
//! GTK's GDK builds its key map this way (gdk/win32/gdkkeys-win32.c): for
//! each layout of GetKeyboardLayoutList it activates the layout, asks
//! GetKeyboardLayoutNameA for its KLID, reads `Layout File` under
//! `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layouts\KLID` (through
//! `HKCU\Keyboard Layout\Substitutes` when that key is not there), loads
//! the system folder's file of that name and calls its
//! `KbdLayerDescriptor`. Without the tables it has no characters for any
//! key, and a GTK program cannot type.
//!
//! What Windows has (`reg2162.c`, Server 2025, x64 and x86):
//!
//! * each layout's key has `Layout File` (REG_SZ, upper case:
//!   "KBDUS.DLL"), `Layout Text` ("US", "German"), `Layout Display Name`
//!   (an `@%SystemRoot%\system32\input.dll,-5000` string) and, for a
//!   language's further layouts, `Layout Id` ("0001"); HKCU's `Keyboard
//!   Layout` has `Preload` ("1" = "00000409"), and `Substitutes` and
//!   `Toggle`, empty. OTW writes all but `Layout Display Name`, whose
//!   strings are in a DLL OTW does not serve (a reader falls back to
//!   `Layout Text`).
//! * the tables' pointers are KBD_LONG_POINTERs: 8 bytes in a 64-bit
//!   process and in a 32-bit one under WOW64 (its high half 0), each
//!   structure laid out with them naturally aligned; 4 bytes only on a
//!   32-bit Windows.
//! * the modifiers: VK_SHIFT, VK_CONTROL and VK_MENU as KBDSHIFT 1,
//!   KBDCTRL 2, KBDALT 4; a layout without AltGr has the levels base,
//!   Shift, Ctrl, Shift+Ctrl (`ModNumber` 0 1 2 3), one with AltGr also
//!   AltGr (Ctrl+Alt, 6) and Shift+AltGr (7) (German: 0 1 3 4 F F 2 5;
//!   SHFT_INVALID 0x0F for the rest). `fLocaleFlags` is KBD_VERSION 1 in
//!   the high word and KLLF_ALTGR 1 with AltGr.
//! * a key's entry: its virtual key, its Caps Lock attributes (CAPLOK 1,
//!   SGCAPS 2, CAPLOKALTGR 4), a character per level, WCH_NONE 0xF000
//!   where it types nothing, WCH_DEAD 0xF001 where it is a dead key; a
//!   dead key's entry is followed by one of virtual key 0xFF with the
//!   dead characters at those levels (WCH_NONE elsewhere), an SGCAPS
//!   key's by one of its own virtual key with the Caps Lock characters
//!   (the 0xFF one has both where a key is the two: Czech 3). Tables end
//!   with an entry of virtual key 0, the list of tables with a NULL one.
//!
//! OTW's tables have one character table, of all the levels, for the
//! keys of its layouts' main block (`kbdlayout::Table::keys`); the other
//! keys (Tab, Enter, the keypad: GDK names them by their virtual key
//! alone) are not in it. A letter's Ctrl level is WCH_NONE (Windows'
//! tables have none: ToUnicode makes the control character itself); the
//! other keys' Ctrl characters are `kbdlayout::ctrl_char`'s. The dead
//! keys' compositions are there (DEADKEY), the key names and the scan
//! code tables are not (NULL: GDK reads neither; MapVirtualKey is
//! OTW's own). Nothing of Microsoft's files is in it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::kbdlayout::{self, Layout};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// The one function a layout DLL exports.
pub const DESCRIPTOR: &str = "KbdLayerDescriptor";

/// Where the layouts' keys are, under HKEY_LOCAL_MACHINE.
pub const LAYOUTS_KEY: &str = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts";

/// Each layout's DLL, as Windows' registry names it (`reg2162.c`).
const FILES: &[(u32, &str)] = &[
    (0x0000_0409, "KBDUS.DLL"),
    (0x0000_0809, "KBDUK.DLL"),
    (0x0002_0409, "KBDUSX.DLL"),
    (0x0000_0407, "KBDGR.DLL"),
    (0x0000_0807, "KBDSG.DLL"),
    (0x0000_040C, "KBDFR.DLL"),
    (0x0000_100C, "KBDSF.DLL"),
    (0x0000_040A, "KBDSP.DLL"),
    (0x0000_0410, "KBDIT.DLL"),
    (0x0000_0406, "KBDDA.DLL"),
    (0x0000_0414, "KBDNO.DLL"),
    (0x0000_041D, "KBDSW.DLL"),
    (0x0000_040B, "KBDFI.DLL"),
    (0x0000_0415, "KBDPL1.DLL"),
    (0x0001_0415, "KBDPL.DLL"),
    (0x0000_0405, "KBDCZ.DLL"),
    (0x0000_040E, "KBDHU.DLL"),
    (0x0000_0419, "KBDRU.DLL"),
];

const KBDSHIFT: u8 = 1;
const KBDCTRL: u8 = 2;
const KBDALT: u8 = 4;
const SHFT_INVALID: u8 = 0x0F;
const WCH_NONE: u16 = 0xF000;
const WCH_DEAD: u16 = 0xF001;
const KLLF_ALTGR: u32 = 1;
const KBD_VERSION: u32 = 1;
const VK_SHIFT: u8 = 0x10;
const VK_CONTROL: u8 = 0x11;
const VK_MENU: u8 = 0x12;

/// The file of a layout (`KBDUS.DLL`).
pub fn file_of(layout: &Layout) -> &'static str {
    FILES.iter().find(|(klid, _)| *klid == layout.klid).map_or("KBDUS.DLL", |(_, file)| file)
}

/// The layout whose DLL `dll` is (a name or a path, any case).
pub fn layout_of_dll(dll: &str) -> Option<&'static Layout> {
    let name = dll.rsplit(['\\', '/']).next().unwrap_or(dll);
    let stem = name.strip_suffix(".dll").or_else(|| name.strip_suffix(".DLL")).unwrap_or(name);
    let (klid, _) = FILES.iter().find(|(_, file)| file[..file.len() - 4].eq_ignore_ascii_case(stem))?;
    kbdlayout::by_klid(*klid)
}

/// A layout's values under its key in `LAYOUTS_KEY`: `Layout File`,
/// `Layout Text` and, for a language's further layout, `Layout Id` (the
/// HKL's high word's low digits: 0xF0070415 is "0007").
pub fn registry_values(layout: &Layout) -> Vec<(&'static str, String)> {
    // (Windows 11's text of 0000040C names it apart from its newer
    // standard AZERTY layout.)
    let text = if layout.klid == 0x040C { "French (Legacy, AZERTY)" } else { layout.name };
    let mut values = vec![("Layout File", file_of(layout).to_owned()), ("Layout Text", text.to_owned())];
    let high = layout.hkl() >> 16;
    if high & 0xF000 == 0xF000 {
        values.push(("Layout Id", format!("{:04X}", high & 0x0FFF)));
    }
    values
}

/// HKCU's `Keyboard Layout\Preload` and `Substitutes` for the session's
/// layouts (HKLs, in order): "1", "2", ... the KLIDs; a language's further
/// layout as its language's KLID with a substitute naming the layout, as
/// Windows writes them, unless the language's first layout is there too
/// (then the layout's own KLID).
pub fn preload(hkls: &[u32]) -> (Vec<(String, String)>, Vec<(String, String)>) {
    let layouts: Vec<&Layout> = hkls.iter().map(|&hkl| kbdlayout::of(hkl)).collect();
    let (mut preload, mut substitutes) = (Vec::new(), Vec::new());
    for (index, layout) in layouts.iter().enumerate() {
        let language = layout.klid & 0xFFFF;
        let first_there = layouts.iter().any(|other| other.klid == language);
        let name = if layout.klid != language && !first_there {
            let text = kbdlayout::klid_text(language);
            substitutes.push((text.clone(), kbdlayout::klid_text(layout.klid)));
            text
        } else {
            kbdlayout::klid_text(layout.klid)
        };
        if !preload.iter().any(|(_, value)| *value == name) {
            preload.push(((index + 1).to_string(), name));
        }
    }
    (preload, substitutes)
}

/// A level of the tables: the modifier bits that choose it.
fn levels(layout: &Layout) -> &'static [u8] {
    if layout.altgr {
        // base, Shift, AltGr, Ctrl, Shift+Ctrl, Shift+AltGr (Windows'
        // German order).
        &[0, KBDSHIFT, KBDCTRL | KBDALT, KBDCTRL, KBDSHIFT | KBDCTRL, KBDSHIFT | KBDCTRL | KBDALT]
    } else {
        &[0, KBDSHIFT, KBDCTRL, KBDSHIFT | KBDCTRL]
    }
}

/// What key `key` types at the level of modifier bits `bits`: a
/// character, a dead key's (`true`), or nothing.
fn typed_at(layout: &Layout, key: &kbdlayout::Key, bits: u8) -> Option<(u16, bool)> {
    let unit = |c: char| u32::from(c) as u16;
    if bits & KBDCTRL != 0 && bits & KBDALT == 0 {
        if (0x41..=0x5A).contains(&key.vk) {
            return None;
        }
        return kbdlayout::ctrl_char(layout.klid, u32::from(key.vk), bits & KBDSHIFT != 0).map(|c| (c as u16, false));
    }
    let at = usize::from(bits & KBDALT != 0) * 2 + usize::from(bits & KBDSHIFT != 0);
    let c = key.chars[at];
    (c != '\0').then(|| (unit(c), key.dead & 1 << at != 0))
}

/// The tables of `layout` as KbdLayerDescriptor gives them, to be put at
/// guest address `base`, with pointers of `ptr` bytes (8: a 64-bit
/// process, or a 32-bit one under WOW64; 4: 32-bit Windows). The
/// KBDTABLES structure is first.
pub fn tables(layout: &Layout, ptr: u32, base: u32) -> Vec<u8> {
    let p = ptr as usize;
    let levels = levels(layout);
    let n = levels.len();
    let entry = 2 + 2 * n;
    // KBDTABLES: seven pointers, a byte, two pointers, a DWORD, two bytes,
    // a pointer, then Windows' dwType and dwSubType (zero there too).
    let align = |at: usize| at.div_ceil(p) * p;
    let tables_size = align(align(align(7 * p + 1) + 2 * p + 4 + 2) + p + 8);
    let mut out = vec![0u8; tables_size];
    let put_ptr = |out: &mut Vec<u8>, at: usize, value: u32| {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    };
    // VK_TO_BIT, then MODIFIERS.
    let vk_to_bit = out.len();
    out.extend_from_slice(&[VK_SHIFT, KBDSHIFT, VK_CONTROL, KBDCTRL, VK_MENU, KBDALT, 0, 0]);
    out.resize(align(out.len()), 0);
    let modifiers = out.len();
    let max: u8 = if layout.altgr { 7 } else { 3 };
    out.resize(modifiers + p, 0);
    put_ptr(&mut out, modifiers, base + vk_to_bit as u32);
    out.extend_from_slice(&u16::from(max).to_le_bytes());
    for bits in 0..=max {
        out.push(levels.iter().position(|&l| l == bits).map_or(SHFT_INVALID, |i| i as u8));
    }
    out.resize(align(out.len()), 0);
    // The characters: an entry per key, and the entry after it of a dead
    // or an SGCAPS key.
    let chars = out.len();
    for key in layout.table.keys {
        let typed: Vec<Option<(u16, bool)>> = levels.iter().map(|&bits| typed_at(layout, key, bits)).collect();
        let dead = typed.iter().any(|t| matches!(t, Some((_, true))));
        let sgcaps = key.caps & 2 != 0;
        out.push(key.vk);
        out.push(key.caps & 7);
        for t in &typed {
            let unit = match t {
                Some((_, true)) => WCH_DEAD,
                Some((c, false)) => *c,
                None => WCH_NONE,
            };
            out.extend_from_slice(&unit.to_le_bytes());
        }
        if dead || sgcaps {
            out.push(if dead { 0xFF } else { key.vk });
            out.push(0);
            for (level, t) in typed.iter().enumerate() {
                let caps = |at: usize| if key.sg[at] == '\0' { WCH_NONE } else { u32::from(key.sg[at]) as u16 };
                let unit = match t {
                    _ if sgcaps && level < 2 => caps(level),
                    Some((c, true)) => *c,
                    Some((c, false)) if sgcaps => *c,
                    _ => WCH_NONE,
                };
                out.extend_from_slice(&unit.to_le_bytes());
            }
        }
    }
    out.resize(out.len() + entry, 0);
    out.resize(align(out.len()), 0);
    // VK_TO_WCHAR_TABLE: this one, and the NULL one after it.
    let wchar_tables = out.len();
    let row = 2 * p;
    out.resize(wchar_tables + 2 * row, 0);
    put_ptr(&mut out, wchar_tables, base + chars as u32);
    out[wchar_tables + p] = n as u8;
    out[wchar_tables + p + 1] = entry as u8;
    // DEADKEY: (base character | accent << 16, composed, flags), ending
    // with a zero entry.
    let dead_keys = out.len();
    for (accent, pairs) in layout.table.dead {
        for (plain, composed) in pairs.iter() {
            let both = (u32::from(*plain) & 0xFFFF) | (u32::from(*accent) & 0xFFFF) << 16;
            out.extend_from_slice(&both.to_le_bytes());
            out.extend_from_slice(&(u32::from(*composed) as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
        }
    }
    out.extend_from_slice(&[0; 8]);
    put_ptr(&mut out, 0, base + modifiers as u32);
    put_ptr(&mut out, p, base + wchar_tables as u32);
    if !layout.table.dead.is_empty() {
        put_ptr(&mut out, 2 * p, base + dead_keys as u32);
    }
    let flags = align(align(7 * p + 1) + 2 * p);
    let locale = KBD_VERSION << 16 | if layout.altgr { KLLF_ALTGR } else { 0 };
    out[flags..flags + 4].copy_from_slice(&locale.to_le_bytes());
    out
}

/// Where the layout DLLs' module handles are in a 32-bit process's
/// system span (below WIN32U's image): 64 KiB apart, in `FILES`' order.
const HANDLES: u32 = 0xBE00_0000;

/// The module handle of the layout DLL of stem `stem` (`kbdus`, lower
/// case).
pub fn module_handle(stem: &str) -> Option<u32> {
    let at = FILES.iter().position(|(_, file)| file[..file.len() - 4].eq_ignore_ascii_case(stem))?;
    Some(HANDLES + at as u32 * 0x1_0000)
}

/// The DLL behind a module handle of `module_handle`.
pub fn module_name(handle: u32) -> Option<&'static str> {
    let offset = handle.checked_sub(HANDLES)?;
    if offset % 0x1_0000 != 0 {
        return None;
    }
    FILES.get((offset / 0x1_0000) as usize).map(|(_, file)| *file)
}

/// Whether `dll` is one of the layout DLLs OTW serves.
pub fn is_layout_dll(dll: &str) -> bool {
    layout_of_dll(dll).is_some()
}

pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    (name == DESCRIPTOR && is_layout_dll(dll)).then_some(0)
}

/// The tables' pointer size in this process: a 64-bit one's, and a
/// 32-bit one's under WOW64 (what IsWow64Process tells it), are 8 bytes.
fn pointer_size(ctx: &ApiContext) -> u32 {
    let shared = ctx.shared.borrow();
    if shared.x64 || shared.needs_nt { 8 } else { 4 }
}

/// KbdLayerDescriptor(): the layout's tables, made once per process (the
/// same address each call, as a DLL's own data), NULL if they cannot be.
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str) -> Option<ApiOutcome> {
    arg_count(dll, name)?;
    let layout = layout_of_dll(dll)?;
    if let Some(&at) = ctx.shared.borrow().nt6.kbd_tables.get(&layout.klid) {
        return Some(ApiOutcome::new(at, 0));
    }
    let ptr = pointer_size(ctx);
    // (The heap's blocks are 16-byte aligned, more than the tables need.)
    let size = tables(layout, ptr, 0).len() as u32;
    let at = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    if at == 0 || memory.write_bytes(at, &tables(layout, ptr, at)).is_none() {
        return Some(ApiOutcome::new(0, 0));
    }
    ctx.shared.borrow_mut().nt6.kbd_tables.insert(layout.klid, at);
    Some(ApiOutcome::new(at, 0))
}

#[cfg(test)]
#[path = "kbddll_tests.rs"]
mod tests;
