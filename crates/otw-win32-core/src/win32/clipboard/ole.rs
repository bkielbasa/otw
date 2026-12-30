//! OLE's clipboard: data objects, `OleSetClipboard`/`OleGetClipboard` and OLE's clipboard window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── OLE data objects ─────────────────────────────────────────────────────

/// Call method `index` of a COM interface (stdcall, `this` first): its
/// HRESULT (the low half of what it returned). The object, its vtable and
/// the method at their whole addresses, the vtable's entries of the
/// process's width: a 64-bit program's object, vtable and code may be
/// above 4 GiB (#1652). `args` are values that fit in 32 bits (DWORDs,
/// OTW's own scratch memory); [`com_call_wide`] takes the program's
/// pointers whole. None for a null object, vtable or method.
pub fn com_call(memory: &mut dyn GuestMemory, object: impl Into<u64>, index: u32, args: &[u32]) -> Option<u32> {
    let args: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
    com_call_wide(memory, object.into(), index, &args)
}

/// [`com_call`] with arguments of the pointer's width (a 64-bit program's
/// pointers whole).
pub fn com_call_wide(memory: &mut dyn GuestMemory, object: u64, index: u32, args: &[u64]) -> Option<u32> {
    use crate::win32::nt6::typeinfo::{call_method, read_ptr};
    if object == 0 {
        return None;
    }
    let size = u64::from(memory.ptr_size());
    let vtable = read_ptr(memory, object);
    if vtable == 0 || read_ptr(memory, vtable + u64::from(index) * size) == 0 {
        return None;
    }
    call_method(memory, object, index, args).map(|value| value as u32)
}

/// FORMATETC { cfFormat, ptd, dwAspect, lindex, tymed } and STGMEDIUM
/// { tymed, handle, pUnkForRelease } as a 32- or 64-bit process lays
/// them out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OleLayout {
    pub x64: bool,
}

impl OleLayout {
    pub fn of(memory: &dyn GuestMemory) -> Self {
        OleLayout { x64: memory.ptr_size() == 8 }
    }
    pub fn formatetc_size(self) -> u32 {
        if self.x64 { 32 } else { 20 }
    }
    pub fn medium_size(self) -> u32 {
        if self.x64 { 24 } else { 12 }
    }
    /// A FORMATETC asking for `cf` in `tymed` (any device, the content).
    pub fn formatetc(self, cf: u32, tymed: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(32);
        out.extend_from_slice(&(cf as u16).to_le_bytes());
        out.extend_from_slice(if self.x64 { &[0u8; 14] } else { &[0u8; 6] });
        for value in [1u32, u32::MAX, tymed] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        if self.x64 {
            out.extend_from_slice(&[0; 4]);
        }
        out
    }
    /// (cfFormat, tymed) of a FORMATETC.
    pub fn read_formatetc(self, memory: &mut dyn GuestMemory, at: u32) -> (u32, u32) {
        self.read_formatetc_at(memory, at.into())
    }
    /// [`read_formatetc`](Self::read_formatetc) at a whole address (a
    /// 64-bit program's may be above 4 GiB, #1652).
    pub fn read_formatetc_at(self, memory: &mut dyn GuestMemory, at: u64) -> (u32, u32) {
        let cf = memory.read_bytes_at(at, 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])));
        (cf, read_u32_at(memory, at + if self.x64 { 24 } else { 16 }))
    }
    /// (tymed, handle, pUnkForRelease) of a STGMEDIUM, the object whole.
    pub fn read_medium(self, memory: &mut dyn GuestMemory, at: u32) -> (u32, u32, u64) {
        self.read_medium_at(memory, at.into())
    }
    /// [`read_medium`](Self::read_medium) at a whole address (a 64-bit
    /// program's may be above 4 GiB, its object too, #1652).
    pub fn read_medium_at(self, memory: &mut dyn GuestMemory, at: u64) -> (u32, u32, u64) {
        let tymed = read_u32_at(memory, at);
        if self.x64 {
            (tymed, read_u64_at(memory, at + 8) as u32, read_u64_at(memory, at + 16))
        } else {
            (tymed, read_u32_at(memory, at + 4), u64::from(read_u32_at(memory, at + 8)))
        }
    }
    /// The STGMEDIUM's object (an IStream, an IStorage) whole.
    pub fn medium_object(self, memory: &mut dyn GuestMemory, at: u64) -> u64 {
        if self.x64 { read_u64_at(memory, at + 8) } else { u64::from(read_u32_at(memory, at + 4)) }
    }
    pub fn write_medium(self, memory: &mut dyn GuestMemory, at: u32, tymed: u32, handle: u32) {
        self.write_medium_at(memory, at.into(), tymed, handle);
    }
    /// [`write_medium`](Self::write_medium) at a whole address.
    pub fn write_medium_at(self, memory: &mut dyn GuestMemory, at: u64, tymed: u32, handle: u32) {
        let mut out = vec![0u8; self.medium_size() as usize];
        out[..4].copy_from_slice(&tymed.to_le_bytes());
        let at_handle = if self.x64 { 8 } else { 4 };
        out[at_handle..at_handle + 4].copy_from_slice(&handle.to_le_bytes());
        let _ = memory.write_bytes_at(at, &out);
    }
}

fn read_u32_at(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u64_at(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    memory.read_bytes_at(at, 8).map_or(0, |b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
}

/// Release a STGMEDIUM (ReleaseStgMedium), at its whole address.
pub fn release_medium(ctx: &ApiContext, memory: &mut dyn GuestMemory, medium: impl Into<u64>) {
    let medium = medium.into();
    let layout = OleLayout::of(memory);
    let (tymed, handle, release) = layout.read_medium_at(memory, medium);
    if release != 0 {
        com_call(memory, release, 2, &[]);
    } else if handle != 0 {
        match tymed {
            TYMED_HGLOBAL => {
                ctx.shared.borrow_mut().heap.global_free(handle);
            }
            TYMED_GDI | TYMED_ENHMF => {
                ctx.shared.borrow_mut().gdi.objects.remove(&handle);
            }
            // The METAFILEPICT and its metafile.
            TYMED_MFPICT => free_handle(ctx, memory, CF_METAFILEPICT, handle),
            _ => {}
        }
    }
    let _ = memory.write_bytes_at(medium, &vec![0u8; layout.medium_size() as usize]);
}

/// The formats a guest IDataObject offers (EnumFormatEtc), as (format,
/// medium) to ask it for: memory, and a GDI bitmap for CF_BITMAP; what
/// QueryGetData accepts of the usual ones when it lists none.
fn offered_formats(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> Vec<(u32, u32)> {
    let layout = OleLayout::of(memory);
    let scratch = ctx.shared.borrow_mut().heap.alloc(96).unwrap_or(0);
    if scratch == 0 {
        return Vec::new();
    }
    let (fmt, enum_out, fetched) = (scratch, scratch + 64, scratch + 72);
    let mut offered: Vec<(u32, u32)> = Vec::new();
    let _ = memory.write_ptr(enum_out, 0);
    if com_call(memory, object, 8, &[1, enum_out]) == Some(0) {
        // (Whole: a 64-bit program's enumerator may be above 4 GiB.)
        let enumerator = crate::win32::nt6::typeinfo::read_ptr(memory, u64::from(enum_out));
        if enumerator != 0 {
            for _ in 0..32 {
                let _ = memory.write_u32(fetched, 0);
                let result = com_call(memory, enumerator, 3, &[1, fmt, fetched]);
                if result != Some(0) || memory.read_u32(fetched) != Some(1) {
                    break;
                }
                offered.push(layout.read_formatetc(memory, fmt));
            }
            com_call(memory, enumerator, 2, &[]);
        }
    }
    if offered.is_empty() {
        for (cf, tymed) in [(CF_DIB, TYMED_HGLOBAL), (CF_BITMAP, TYMED_GDI), (CF_TEXT, TYMED_HGLOBAL)] {
            let _ = memory.write_bytes(fmt, &layout.formatetc(cf, tymed));
            if com_call(memory, object, 5, &[fmt]) == Some(0) {
                offered.push((cf, tymed));
            }
        }
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (cf, tymed) in offered {
        let want = tymed_of(cf);
        if cf != 0 && tymed & want != 0 && !out.iter().any(|(c, _)| *c == cf) {
            out.push((cf, want));
        }
    }
    out
}

/// What a guest IDataObject offers, read into host bytes: each format it
/// offers that comes in global memory or as a bitmap (made a DIB). A drag
/// into another process carries this there.
pub fn read_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) -> Vec<(ClipFormat, Vec<u8>)> {
    offered_formats(ctx, memory, object)
        .into_iter()
        .filter_map(|(cf, tymed)| ole_get(ctx, memory, object, cf, tymed))
        .collect()
}

/// Ask a guest IDataObject for `cf` in medium `tymed` (GetData): the
/// format and bytes the clipboard keeps of it.
fn ole_get(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, cf: u32, tymed: u32) -> Option<(ClipFormat, Vec<u8>)> {
    let layout = OleLayout::of(memory);
    let scratch = ctx.shared.borrow_mut().heap.alloc(64)?;
    let (fmt, medium) = (scratch, scratch + 32);
    let _ = memory.write_bytes(fmt, &layout.formatetc(cf, tymed));
    layout.write_medium(memory, medium, 0, 0);
    let mut entry = None;
    if com_call(memory, object, 3, &[fmt, medium]) == Some(0) {
        let (got, handle, _) = layout.read_medium(memory, medium);
        if std::env::var_os("OTW_TRACE_CLIPBOARD").is_some() {
            eprintln!("[clipboard] GetData cf={cf} tymed={got} handle={handle:#x}");
        }
        entry = match (cf, got) {
            (CF_BITMAP, TYMED_GDI) => bitmap_surface(ctx, memory, handle).map(|s| (ClipFormat::Standard(CF_DIB), surface_to_dib(&s))),
            (CF_METAFILEPICT, TYMED_MFPICT) => picture_bytes(ctx, memory, handle).map(|b| (ClipFormat::Standard(CF_METAFILEPICT), b)),
            (CF_ENHMETAFILE, TYMED_ENHMF) => crate::win32::emfdc::clipboard_bytes(ctx, handle).map(|b| (ClipFormat::Standard(CF_ENHMETAFILE), b)),
            (CF_TEXT | CF_OEMTEXT, TYMED_HGLOBAL) => global_bytes(ctx, memory, handle).map(|b| (ClipFormat::Standard(CF_TEXT), text_of(&b))),
            (CF_UNICODETEXT, TYMED_HGLOBAL) => global_bytes(ctx, memory, handle)
                .map(|b| (ClipFormat::Standard(CF_UNICODETEXT), units_of(&b).iter().flat_map(|u| u.to_le_bytes()).collect())),
            (_, TYMED_HGLOBAL) => global_bytes(ctx, memory, handle).map(|b| (format_of(ctx, cf), b)),
            _ => None,
        };
        release_medium(ctx, memory, medium);
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    entry
}

/// OleSetClipboard(object): the clipboard emptied, and what the data
/// object offers promised there by OLE's clipboard window of this
/// process, as on Windows: each format is asked of the object
/// (IDataObject::GetData) only when someone wants it (WM_RENDERFORMAT),
/// the rest by OleFlushClipboard or as the window goes
/// (WM_RENDERALLFORMATS). NULL: only emptied. The listeners are told
/// once. The object kept whole (a 64-bit program's may be above 4 GiB,
/// #1652).
pub fn ole_set(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: impl Into<u64>) {
    let object = object.into();
    sync(ctx, memory);
    let window = if object != 0 { ole_window(ctx, memory) } else { 0 };
    // OLE's clipboard window opens the clipboard for it.
    let open = std::mem::replace(&mut ctx.shared.borrow_mut().clipboard.open, if window != 0 { window } else { u32::MAX });
    empty_as(ctx, memory, window);
    if object != 0 {
        com_call(memory, object, 1, &[]);
        let offered = offered_formats(ctx, memory, object);
        if std::env::var_os("OTW_TRACE_CLIPBOARD").is_some() {
            eprintln!("[clipboard] OleSetClipboard: {window:#x} promises {offered:?}");
        }
        let promised: Vec<ClipFormat> = offered.iter().map(|&(cf, _)| format_of(ctx, cf)).collect();
        {
            let mut shared = ctx.shared.borrow_mut();
            let clipboard = &mut shared.clipboard;
            clipboard.entries.clear();
            clipboard.delayed.clear();
            for format in promised {
                if !clipboard.delayed.contains(&format) {
                    clipboard.delayed.push(format);
                }
            }
            clipboard.ole_formats = offered.clone();
            clipboard.ole_source = object;
            clipboard.owner = window;
        }
        publish(ctx, memory);
        // The host's clipboard is given the text at once.
        if host_enabled(memory) && offered.iter().any(|&(cf, _)| matches!(cf, CF_TEXT | CF_UNICODETEXT | CF_OEMTEXT)) {
            ask_owner(ctx, memory, CF_TEXT);
            if let Some(text) = stored(ctx, &ClipFormat::Standard(CF_TEXT)) {
                push_host(ctx, &text);
            }
        }
    }
    let dirty = {
        let mut shared = ctx.shared.borrow_mut();
        shared.clipboard.open = open;
        std::mem::take(&mut shared.clipboard.dirty)
    };
    if dirty {
        notify(ctx, memory);
    }
}

/// The class of OLE's clipboard window.
pub const OLE_WINDOW_CLASS: &str = "CLIPBRDWNDCLASS";

/// This process's OLE clipboard window, made (message-only, on the
/// calling thread) the first time.
pub(super) fn ole_window(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let existing = ctx.shared.borrow().clipboard.ole_window;
    if existing != 0 && crate::win32::user::is_window(ctx, existing) {
        return existing;
    }
    crate::win32::user::ensure_builtin_classes(ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        if !shared.gui.classes.iter().any(|c| c.name.eq_ignore_ascii_case(OLE_WINDOW_CLASS)) {
            let atom = 0xC000 + shared.gui.classes.len() as u32;
            shared.gui.classes.push(crate::win32::GuestClass {
                name: OLE_WINDOW_CLASS.to_owned(),
                wndproc: ctx.builtin_proc("OTW_OleClipboardProc"),
                atom,
                ..crate::win32::GuestClass::default()
            });
        }
    }
    let hwnd = crate::win32::user::create_window(
        ctx,
        memory,
        crate::win32::user::CreateParams {
            class: OLE_WINDOW_CLASS.to_owned(),
            title: b"ClipboardWindow".to_vec(),
            style: 0x8000_0000 | 0x0400_0000, // WS_POPUP | WS_CLIPSIBLINGS
            parent: crate::win32::user::HWND_MESSAGE,
            ..Default::default()
        },
    );
    ctx.shared.borrow_mut().clipboard.ole_window = hwnd;
    hwnd
}

/// OLE's clipboard window's procedure: it renders a format of the data
/// object it put there when asked (WM_RENDERFORMAT), all of the ones still
/// promised as it goes (WM_RENDERALLFORMATS), and lets the object go when
/// the contents are replaced (WM_DESTROYCLIPBOARD) or it is destroyed.
pub fn ole_window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        WM_RENDERFORMAT => {
            ole_render(ctx, memory, wparam);
            0
        }
        WM_RENDERALLFORMATS => {
            let owns = ctx.shared.borrow().clipboard.system.with(|s| s.owner == hwnd);
            if owns {
                ole_render_all(ctx, memory);
            }
            0
        }
        WM_DESTROYCLIPBOARD => {
            ole_release(ctx, memory);
            0
        }
        0x0002 => {
            // WM_DESTROY
            ole_release(ctx, memory);
            let mut shared = ctx.shared.borrow_mut();
            if shared.clipboard.ole_window == hwnd {
                shared.clipboard.ole_window = 0;
            }
            0
        }
        _ => crate::win32::user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// Let the data object OleSetClipboard was given go.
fn ole_release(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let source = {
        let mut shared = ctx.shared.borrow_mut();
        shared.clipboard.ole_formats.clear();
        std::mem::take(&mut shared.clipboard.ole_source)
    };
    if source != 0 {
        com_call(memory, source, 2, &[]);
    }
}

/// Render promised format `cf` from the data object (GetData): there,
/// or not promised any more if the object would not give it.
fn ole_render(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u32) {
    let (source, tymed) = {
        let shared = ctx.shared.borrow();
        let clipboard = &shared.clipboard;
        (clipboard.ole_source, clipboard.ole_formats.iter().find(|(c, _)| *c == cf).map(|&(_, t)| t))
    };
    let entry = match (source, tymed) {
        (0, _) | (_, None) => None,
        (source, Some(tymed)) => ole_get(ctx, memory, source, cf, tymed),
    };
    let asked = format_of(ctx, cf);
    {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        clipboard.delayed.retain(|f| *f != asked);
        if let Some((format, bytes)) = entry {
            clipboard.delayed.retain(|f| *f != format);
            clipboard.entries.retain(|(f, _)| *f != format);
            clipboard.entries.push((format, bytes));
        }
        clipboard.generation += 1;
    }
    // (The contents did not change, they arrived.)
    publish_quietly(ctx);
}

/// Render every format the data object still has promised.
fn ole_render_all(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let formats = ctx.shared.borrow().clipboard.ole_formats.clone();
    for (cf, _) in formats {
        let format = format_of(ctx, cf);
        if ctx.shared.borrow().clipboard.delayed.contains(&format) {
            ole_render(ctx, memory, cf);
        }
    }
}

/// OleFlushClipboard: what the data object put there is rendered (each
/// format still promised) and the object let go; the data stays after
/// the program ends, and OleIsCurrentClipboard is S_FALSE from then.
pub fn ole_flush(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    sync(ctx, memory);
    let (source, window) = {
        let shared = ctx.shared.borrow();
        (shared.clipboard.ole_source, shared.clipboard.ole_window)
    };
    if source == 0 {
        return;
    }
    let owns = window != 0 && ctx.shared.borrow().clipboard.system.with(|s| s.owner == window);
    if owns {
        ole_render_all(ctx, memory);
    }
    ole_release(ctx, memory);
}

/// OleInitialize: one more use of OLE in this process.
pub fn ole_initialized(ctx: &ApiContext) {
    ctx.shared.borrow_mut().clipboard.ole_inits += 1;
}

/// OleUninitialize: the last one takes OLE's clipboard window away (what
/// it still promised is rendered as it goes, WM_RENDERALLFORMATS).
pub fn ole_uninitialized(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let last = {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        if clipboard.ole_inits == 0 {
            return;
        }
        clipboard.ole_inits -= 1;
        clipboard.ole_inits == 0
    };
    if last {
        ole_window_goes(ctx, memory);
    }
}

/// The process ends (ExitProcess): its OLE clipboard window goes as its
/// thread's windows do on Windows, rendering what it still promised.
pub fn process_exiting(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    ole_window_goes(ctx, memory);
}

fn ole_window_goes(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let window = ctx.shared.borrow().clipboard.ole_window;
    if window != 0 && crate::win32::user::is_window(ctx, window) {
        crate::win32::user::destroy_window(ctx, memory, window);
    }
    ctx.shared.borrow_mut().clipboard.ole_window = 0;
}

// ── Dropped files (WM_DROPFILES, CF_HDROP) ───────────────────────────────
