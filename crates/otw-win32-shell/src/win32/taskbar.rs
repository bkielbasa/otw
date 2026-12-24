//! `CLSID_TaskbarList` (served by SHELL32 through OLE32): `ITaskbarList`
//! to `ITaskbarList4`, one object answering all four. A program adds and
//! removes its windows' taskbar buttons, shows progress on them, an overlay
//! icon or thumbnail buttons. OTW's desktop has its own window list, so the
//! calls change nothing and succeed, as on Windows with a taskbar.
//!
//! Tk 9 (tkinter's, Python 3.15) makes one for `wm iconbadge` at its first
//! toplevel and, when CoCreateInstance fails, prints "Unable to initialize
//! ITaskbarList3 API" and calls Release through the NULL it got: tkinter
//! died with an access violation in tcl9tk90.dll (#1913).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{com::guid, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_OUTOFMEMORY: u32 = 0x8007_000E;

pub const CLSID: &str = "56FDF344-FD6D-11D0-958A-006097C9A090";
/// IUnknown, ITaskbarList, ITaskbarList2, ITaskbarList3, ITaskbarList4:
/// each extends the one before, so the one vtable serves them all.
const IIDS: [&str; 5] = [
    "00000000-0000-0000-C000-000000000046",
    "56FDF342-FD6D-11D0-958A-006097C9A090",
    "602D4995-B13A-429B-A66E-1935E44F4317",
    "EA1AFB91-9E28-4B86-90E9-9E9F8A5EEFAF",
    "C43DC798-95D1-4BEA-9030-BB99E2983A1A",
];

/// The methods in vtable order, with their stack slots (`this` first; a
/// ULONGLONG takes two of a 32-bit caller's).
const METHODS: [(&str, usize); 21] = [
    ("Taskbar_QueryInterface", 3),
    ("Taskbar_AddRef", 1),
    ("Taskbar_Release", 1),
    // ITaskbarList
    ("Taskbar_HrInit", 1),
    ("Taskbar_AddTab", 2),
    ("Taskbar_DeleteTab", 2),
    ("Taskbar_ActivateTab", 2),
    ("Taskbar_SetActiveAlt", 2),
    // ITaskbarList2
    ("Taskbar_MarkFullscreenWindow", 3),
    // ITaskbarList3
    ("Taskbar_SetProgressValue", 6),
    ("Taskbar_SetProgressState", 3),
    ("Taskbar_RegisterTab", 3),
    ("Taskbar_UnregisterTab", 2),
    ("Taskbar_SetTabOrder", 3),
    ("Taskbar_SetTabActive", 4),
    ("Taskbar_ThumbBarAddButtons", 4),
    ("Taskbar_ThumbBarUpdateButtons", 4),
    ("Taskbar_ThumbBarSetImageList", 3),
    ("Taskbar_SetOverlayIcon", 4),
    ("Taskbar_SetThumbnailTooltip", 3),
    ("Taskbar_SetThumbnailClip", 3),
];

/// ITaskbarList4's one method, after ITaskbarList3's.
const SET_TAB_PROPERTIES: (&str, usize) = ("Taskbar_SetTabProperties", 3);

/// The vtable's entry points (OLE32's thunks).
pub fn methods() -> impl Iterator<Item = &'static str> {
    METHODS.iter().chain([&SET_TAB_PROPERTIES]).map(|(name, _)| *name)
}

pub fn arg_count(name: &str) -> Option<usize> {
    METHODS.iter().chain([&SET_TAB_PROPERTIES]).find(|(m, _)| *m == name).map(|(_, n)| *n)
}

pub fn is_class(clsid: &[u8]) -> bool {
    clsid == guid(CLSID)
}

fn known(iid: &[u8]) -> bool {
    IIDS.iter().any(|i| iid == guid(i))
}

fn refs(memory: &mut dyn GuestMemory, object: u32) -> u32 {
    let size = memory.ptr_size();
    memory.read_u32(object + size).unwrap_or(0)
}

fn set_refs(memory: &mut dyn GuestMemory, object: u32, count: u32) {
    let size = memory.ptr_size();
    let _ = memory.write_u32(object + size, count);
}

/// `CoCreateInstance(CLSID_TaskbarList, ...)`: the interface `iid` asks for.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8], out: u32) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    if !known(iid) {
        let _ = memory.write_ptr(out, 0);
        return E_NOINTERFACE;
    }
    let size = memory.ptr_size();
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(2 * size) else {
        let _ = memory.write_ptr(out, 0);
        return E_OUTOFMEMORY;
    };
    let names: Vec<&str> = methods().collect();
    crate::win32::set_vtable(ctx, memory, object, &names);
    set_refs(memory, object, 1);
    let _ = memory.write_ptr(out, u64::from(object));
    S_OK
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count.min(3) {
        return None;
    }
    let this = args[0];
    use crate::win32::nt6::typeinfo::write_ptr;
    let w = crate::win32::x64::whole_args(ctx, &args[..count.min(args.len())]);
    let value = match name {
        "Taskbar_QueryInterface" => {
            let iid = memory.read_bytes_at(w[1], 16).unwrap_or_default();
            if w[2] == 0 {
                E_POINTER
            } else if known(&iid) {
                let count = refs(memory, this) + 1;
                set_refs(memory, this, count);
                write_ptr(memory, w[2], u64::from(this));
                S_OK
            } else {
                write_ptr(memory, w[2], 0);
                E_NOINTERFACE
            }
        }
        "Taskbar_AddRef" => {
            let count = refs(memory, this) + 1;
            set_refs(memory, this, count);
            count
        }
        "Taskbar_Release" => {
            let count = refs(memory, this).saturating_sub(1);
            set_refs(memory, this, count);
            if count == 0 {
                ctx.shared.borrow_mut().heap.free(this);
            }
            count
        }
        _ => S_OK,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    /// Tk 9's first toplevel: CoCreateInstance(CLSID_TaskbarList, ...,
    /// IID_ITaskbarList3) gives an object, HrInit and the ITaskbarList3
    /// calls succeed, QueryInterface gives every ITaskbarList and nothing
    /// else, the last Release frees it; 32- and 64-bit.
    #[test]
    fn the_taskbar_list_is_made_and_answers_its_four_interfaces() {
        for size in [4, 8] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = size == 8;
            let mut m = Sparse::new(size);
            let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
            assert!(is_class(&guid(CLSID)));
            assert_eq!(create(&ctx, &mut m, &guid(IIDS[3]), 0x100), S_OK);
            let object = m.read_u32(0x100).unwrap();
            assert_ne!(object, 0);
            assert_eq!(call(&mut m, "Taskbar_HrInit", &[object]), S_OK);
            assert_eq!(call(&mut m, "Taskbar_SetOverlayIcon", &[object, 0x1234, 0x10, 0]), S_OK);
            assert_eq!(call(&mut m, "Taskbar_SetProgressValue", &[object, 0x1234, 5, 0, 10, 0]), S_OK);
            assert_eq!(call(&mut m, "Taskbar_SetTabProperties", &[object, 0x1234, 0]), S_OK);
            for iid in IIDS {
                let _ = m.write_bytes(0x200, &guid(iid));
                assert_eq!(call(&mut m, "Taskbar_QueryInterface", &[object, 0x200, 0x108]), S_OK, "{iid}");
                assert_eq!(m.read_u32(0x108), Some(object));
                assert_eq!(call(&mut m, "Taskbar_Release", &[object]), 1);
            }
            let _ = m.write_bytes(0x200, &guid("00000001-0000-0000-C000-000000000046"));
            assert_eq!(call(&mut m, "Taskbar_QueryInterface", &[object, 0x200, 0x108]), E_NOINTERFACE);
            assert_eq!(call(&mut m, "Taskbar_Release", &[object]), 0);
            // Another interface asked for at once: none, and nothing made.
            assert_eq!(create(&ctx, &mut m, &guid("00000001-0000-0000-C000-000000000046"), 0x100), E_NOINTERFACE);
            assert_eq!(m.read_u32(0x100), Some(0));
            // The vtable's order: ITaskbarList4's method is the last.
            assert_eq!(methods().last(), Some("Taskbar_SetTabProperties"));
            assert_eq!(methods().count(), 22);
        }
    }
}
