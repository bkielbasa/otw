//! A drag served for another program, and the data object its target is given.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── A drag served for another program ────────────────────────────────────

/// The drag another program (or the shell) sends this one.
#[derive(Default)]
pub(super) struct Served {
    pub(super) session: u64,
    pub(super) entries: Vec<(ClipFormat, Vec<u8>)>,
    /// The data object its targets are given (a copy of the source's).
    pub(super) object: u32,
    pub(super) under: u32,
    pub(super) local: Local,
    pub(super) cell: u32,
}

/// A drag message for window `hwnd` (`len` bytes at `lparam`), on the
/// window's thread: what its target answers (the effect, or
/// [`NO_TARGET`]).
pub fn serve(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, message: u32, len: u32, lparam: u32) -> u32 {
    let Some(mut payload) = memory.read_bytes(lparam, len as usize).and_then(|b| Payload::decode(&b)) else { return NO_TARGET };
    // (The screen's point, as this program sees it, #1771.)
    payload.at = crate::win32::virtualized::program_point(&ctx.shared.borrow().gui, payload.at);
    if trace() {
        eprintln!("[dragdrop] serve {message:#x} for {hwnd:#x} at {:?} keys {:#x} allowed {:#x}, {} formats", payload.at, payload.keys, payload.allowed, payload.entries.len());
    }
    let state = std::mem::take(ctx.shared.borrow_mut().ext.get_mut::<Served>());
    let (state, answer) = serve_with(ctx, memory, state, hwnd, message, payload);
    *ctx.shared.borrow_mut().ext.get_mut::<Served>() = state;
    answer
}

fn serve_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut state: Served, hwnd: u32, message: u32, payload: Payload) -> (Served, u32) {
    if state.cell == 0 {
        state.cell = ctx.shared.borrow_mut().heap.alloc(4).unwrap_or(0);
    }
    let calls = Calls { cell: state.cell };
    let close = |ctx: &ApiContext, memory: &mut dyn GuestMemory, state: &mut Served| {
        if state.object != 0 {
            com_call(memory, state.object, 2, &[]);
            let _ = ctx;
        }
        state.object = 0;
        state.local = Local::None;
        state.under = 0;
        state.entries.clear();
    };
    match message {
        DRAG_ENTER | DROP_FILES => {
            if state.object != 0 {
                calls.leave(memory, state.local);
                close(ctx, memory, &mut state);
            }
            state.session = payload.session;
            state.entries = payload.entries.clone();
            state.object = snapshot_object(ctx, memory, state.entries.clone());
            snapshot_live(ctx, state.object, payload.session);
            let files = !files_of(&state.entries).is_empty();
            let (under, local) = local_at(ctx, Some(hwnd), payload.at, files);
            state.under = under;
            let mut effect = match calls.enter(ctx, memory, local, state.object, payload.keys, payload.at, payload.allowed) {
                Some(effect) => {
                    state.local = local;
                    effect
                }
                None => {
                    state.local = Local::None;
                    NO_TARGET
                }
            };
            if message == DROP_FILES {
                // The shell's drop: over, and dropped at once.
                if state.local != Local::None {
                    effect = calls.over(memory, state.local, payload.keys, payload.at, payload.allowed);
                    if effect != DROPEFFECT_NONE {
                        let entries = state.entries.clone();
                        let files = move |_: &mut dyn GuestMemory| files_of(&entries);
                        effect = calls.drop(ctx, memory, state.local, state.object, &files, payload.keys, payload.at, payload.allowed).1;
                    } else {
                        calls.leave(memory, state.local);
                    }
                }
                close(ctx, memory, &mut state);
                return (state, effect);
            }
            if state.local == Local::None && effect != NO_TARGET {
                effect = NO_TARGET;
            }
            (state, effect)
        }
        DRAG_OVER => {
            if state.object == 0 || state.session != payload.session {
                return (state, NO_TARGET);
            }
            // Another window of this program under the pointer: its target.
            let files = !files_of(&state.entries).is_empty();
            let (under, local) = local_at(ctx, Some(hwnd), payload.at, files);
            if under != state.under {
                state.under = under;
                if local != state.local {
                    calls.leave(memory, state.local);
                    state.local = match calls.enter(ctx, memory, local, state.object, payload.keys, payload.at, payload.allowed) {
                        Some(_) => local,
                        None => Local::None,
                    };
                }
            }
            if state.local == Local::None {
                return (state, NO_TARGET);
            }
            let effect = calls.over(memory, state.local, payload.keys, payload.at, payload.allowed);
            (state, effect)
        }
        DRAG_LEAVE => {
            if state.session == payload.session && state.object != 0 {
                calls.leave(memory, state.local);
                close(ctx, memory, &mut state);
            }
            (state, 0)
        }
        DRAG_DROP => {
            if state.session != payload.session || state.object == 0 {
                return (state, NO_TARGET);
            }
            let entries = state.entries.clone();
            let files = move |_: &mut dyn GuestMemory| files_of(&entries);
            let (_, effect) = calls.drop(ctx, memory, state.local, state.object, &files, payload.keys, payload.at, payload.allowed);
            close(ctx, memory, &mut state);
            (state, effect)
        }
        _ => (state, NO_TARGET),
    }
}

// ── The data object a target in another process is given ─────────────────

/// The copies of sources' data objects this process holds, by object:
/// its reference count and what it offers.
#[derive(Default)]
pub(super) struct Snapshots {
    pub(super) objects: std::collections::HashMap<u32, Snapshot>,
}

pub(super) struct Snapshot {
    pub(super) refs: u32,
    pub(super) entries: Vec<(ClipFormat, Vec<u8>)>,
    /// The drag whose source is asked for each file's FileContents while
    /// it goes on (#680).
    pub(super) live: Option<u64>,
}

/// An IDataObject (`DropData_`) offering `entries`, with one reference.
pub fn snapshot_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, entries: Vec<(ClipFormat, Vec<u8>)>) -> u32 {
    let object = crate::win32::ole::com_object_of(ctx, memory, DATA_METHODS, "DropData_", 0);
    if object != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.insert(object, Snapshot { refs: 1, entries, live: None });
    }
    object
}

/// The snapshot `object` is of drag `session` of a program: its files'
/// FileContents are asked of the source while the drag goes on.
pub(super) fn snapshot_live(ctx: &ApiContext, object: u32, session: u64) {
    if let Some(snapshot) = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get_mut(&object) {
        snapshot.live = Some(session);
    }
}

/// The bytes of format `cf` a snapshot offers (with the text and DIB
/// forms Windows makes of each other); FileContents: file `lindex`'s,
/// asked of the source while its drag goes on (#680).
fn snapshot_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, cf: u32, lindex: i32) -> Option<Vec<u8>> {
    let format = clipboard::format_of(ctx, cf);
    let (entries, live) = {
        let mut shared = ctx.shared.borrow_mut();
        let snapshot = shared.ext.get_mut::<Snapshots>().objects.get(&object)?;
        (snapshot.entries.clone(), snapshot.live)
    };
    if format == ClipFormat::Named(FILE_CONTENTS.into()) {
        let index = u32::try_from(lindex).ok()?;
        // A program's drag: its source is asked while the drag goes on
        // (what the copy took of FileContents without an index is no
        // file's).
        if let Some(session) = live {
            return ask_source(ctx, memory, session, index);
        }
        return contents_of(&entries).get(index as usize).map(|b| b.to_vec());
    }
    let stored = |cf: u32| {
        let format = clipboard::format_of(ctx, cf);
        entries.iter().find(|(f, _)| *f == format).map(|(_, b)| b.clone())
    };
    match format {
        ClipFormat::Standard(cf) => clipboard::convert(cf, &stored),
        named => entries.iter().find(|(f, _)| *f == named).map(|(_, b)| b.clone()),
    }
}

pub(super) const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
pub(super) const IID_IDATAOBJECT: [u8; 16] = [0x0E, 0x01, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// The method `method` of a `DropData_` data object, `args[0]` the object.
/// The program's pointers (IIDs, FORMATETCs, STGMEDIUMs, out pointers)
/// are taken whole: a 64-bit target's may be above 4 GiB (#1652).
pub fn data_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, args: &[u32]) -> u32 {
    use crate::win32::nt6::typeinfo::write_ptr;
    let wide = crate::win32::x64::whole_args(ctx, args);
    let this = args[0];
    let layout = OleLayout::of(memory);
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes_at(wide[1], 16).unwrap_or_default();
            let found = iid == IID_IUNKNOWN || iid == IID_IDATAOBJECT;
            if wide[2] != 0 {
                write_ptr(memory, wide[2], if found { u64::from(this) } else { 0 });
            }
            if !found {
                return E_NOINTERFACE;
            }
            data_method(ctx, memory, "AddRef", &[this]);
            S_OK
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.ext.get_mut::<Snapshots>().objects.get_mut(&this) {
                Some(snapshot) => {
                    snapshot.refs += 1;
                    snapshot.refs
                }
                None => 0,
            }
        }
        "Release" => {
            let gone = {
                let mut shared = ctx.shared.borrow_mut();
                let objects = &mut shared.ext.get_mut::<Snapshots>().objects;
                match objects.get_mut(&this) {
                    Some(snapshot) => {
                        snapshot.refs = snapshot.refs.saturating_sub(1);
                        let left = snapshot.refs;
                        if left == 0 {
                            objects.remove(&this);
                        }
                        Some(left)
                    }
                    None => None,
                }
            };
            match gone {
                Some(0) => {
                    ctx.shared.borrow_mut().heap.free(this);
                    0
                }
                Some(left) => left,
                None => 0,
            }
        }
        "GetData" | "QueryGetData" => {
            let (cf, tymed) = layout.read_formatetc_at(memory, wide[1]);
            let lindex = read_lindex(layout, memory, wide[1]);
            // Whether it is offered: a file's bytes are not read for that.
            if method == "QueryGetData" && clipboard::format_of(ctx, cf) == ClipFormat::Named(FILE_CONTENTS.into()) {
                let offered = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&this).is_some_and(|s| s.entries.iter().any(|(f, _)| *f == ClipFormat::Named(FILE_CONTENTS.into())));
                return if !offered { DV_E_FORMATETC } else if tymed & TYMED_HGLOBAL == 0 { DV_E_TYMED } else { S_OK };
            }
            let Some(bytes) = snapshot_bytes(ctx, memory, this, cf, lindex) else { return DV_E_FORMATETC };
            if tymed & TYMED_HGLOBAL == 0 {
                return DV_E_TYMED;
            }
            if method == "QueryGetData" {
                return S_OK;
            }
            let Some(handle) = ctx.shared.borrow_mut().heap.alloc(bytes.len().max(1) as u32) else { return E_OUTOFMEMORY };
            let _ = memory.write_bytes(handle, &bytes);
            layout.write_medium_at(memory, wide[2], TYMED_HGLOBAL, handle);
            S_OK
        }
        "GetCanonicalFormatEtc" => {
            if wide[2] != 0 {
                if let Some(bytes) = memory.read_bytes_at(wide[1], layout.formatetc_size() as usize) {
                    let _ = memory.write_bytes_at(wide[2], &bytes);
                    let device = wide[2] + u64::from(memory.ptr_size());
                    write_ptr(memory, device, 0);
                }
            }
            DATA_S_SAMEFORMATETC
        }
        // SetData(format, medium, release): kept ("Performed DropEffect",
        // "DropDescription" and the like a target sets).
        "SetData" => {
            let (cf, _) = layout.read_formatetc_at(memory, wide[1]);
            let (tymed, handle, _) = layout.read_medium_at(memory, wide[2]);
            if tymed != TYMED_HGLOBAL {
                return DV_E_TYMED;
            }
            let bytes = clipboard::global_bytes(ctx, memory, handle).unwrap_or_default();
            let format = clipboard::format_of(ctx, cf);
            // A drop description reaches the source of the drag, which
            // shows it (#710).
            let live = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&this).and_then(|s| s.live);
            if let (Some(session), true) = (live, format == ClipFormat::Named(DROP_DESCRIPTION.into())) {
                set_description(session, DropDescription::parse(&bytes));
            }
            if let Some(snapshot) = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get_mut(&this) {
                snapshot.entries.retain(|(f, _)| *f != format);
                snapshot.entries.push((format, bytes));
            }
            if args[3] != 0 {
                clipboard::release_medium(ctx, memory, wide[2]);
            }
            S_OK
        }
        "EnumFormatEtc" => {
            if args[1] != 1 {
                if wide[2] != 0 {
                    write_ptr(memory, wide[2], 0);
                }
                return 0x8000_4001; // E_NOTIMPL
            }
            let formats: Vec<ClipFormat> = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&this).map(|s| s.entries.iter().map(|(f, _)| f.clone()).collect()).unwrap_or_default();
            let ids: Vec<u32> = formats.iter().map(|f| clipboard::id_of(ctx, f)).collect();
            let enumerator = crate::win32::ole::format_enumerator(ctx, memory, &ids, 0);
            if wide[2] != 0 {
                write_ptr(memory, wide[2], u64::from(enumerator));
            }
            if enumerator == 0 {
                E_OUTOFMEMORY
            } else {
                S_OK
            }
        }
        "GetDataHere" => 0x8000_4001,
        _ => OLE_E_ADVISENOTSUPPORTED,
    }
}

/// The `DropData_` methods (IDataObject's order).
pub const DATA_METHODS: &[&str] = &[
    "DropData_QueryInterface",
    "DropData_AddRef",
    "DropData_Release",
    "DropData_GetData",
    "DropData_GetDataHere",
    "DropData_QueryGetData",
    "DropData_GetCanonicalFormatEtc",
    "DropData_SetData",
    "DropData_EnumFormatEtc",
    "DropData_DAdvise",
    "DropData_DUnadvise",
    "DropData_EnumDAdvise",
];

/// Their argument counts, `this` included.
pub fn data_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DropData_AddRef" | "DropData_Release" => 1,
        "DropData_QueryGetData" | "DropData_DUnadvise" | "DropData_EnumDAdvise" => 2,
        "DropData_QueryInterface" | "DropData_GetData" | "DropData_GetDataHere" | "DropData_GetCanonicalFormatEtc" | "DropData_EnumFormatEtc" => 3,
        "DropData_SetData" => 4,
        "DropData_DAdvise" => 5,
        _ => return None,
    })
}
