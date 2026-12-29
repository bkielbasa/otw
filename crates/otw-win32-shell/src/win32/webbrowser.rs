//! The WebBrowser control (`CLSID_WebBrowser`, Internet Explorer's
//! `Shell.Explorer.2`) as a program hosting it sees it, without a web
//! engine behind it: OTW has no MSHTML, so the page it is told to show is
//! not drawn, but the control is made, sized, activated in place, told
//! where to go and shut down as on Windows.
//!
//! That is what an installer that shows its pages in the control needs to
//! go on. Mozilla's NSIS WebBrowser plug-in (Firefox's stub installer)
//! makes the control with `OleCreate(CLSID_WebBrowser, IID_IOleObject,
//! ...)`, activates it (`IOleObject::DoVerb`), asks for `IWebBrowser2`,
//! calls `put_Silent` and `Navigate`, and then runs its message loop until
//! its script is done: the installation itself runs from timers in that
//! loop, not in the page. Had the control not been made, the plug-in would
//! return at once without that loop, and the installer would sit on an
//! empty window, its timers never called.
//!
//! The object has two interfaces: `IOleObject` at its address and
//! `IWebBrowser2` (with `IWebBrowserApp`, `IWebBrowser` and `IDispatch`)
//! one pointer on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_FAIL: u32 = 0x8000_4005;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const CLASS_E_NOAGGREGATION: u32 = 0x8004_0110;
const OLE_E_NOTRUNNING: u32 = 0x8004_0005;
const VARIANT_TRUE: u32 = 0xFFFF;
/// `READYSTATE_COMPLETE`: the (empty) page is shown.
const READYSTATE_COMPLETE: u32 = 4;
/// `OLEMISC_RECOMPOSEONRESIZE | OLEMISC_CANTLINKINSIDE | OLEMISC_INSIDEOUT
/// | OLEMISC_ACTIVATEWHENVISIBLE | OLEMISC_SETCLIENTSITEFIRST`, as the
/// control's registration says.
const MISC_STATUS: u32 = 0x0002_0191;

/// A GUID's bytes from its text form's parts.
const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> [u8; 16] {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]]
}

/// An OLE interface `{xxxxxxxx-0000-0000-C000-000000000046}`.
const fn ole(d1: u32) -> [u8; 16] {
    guid(d1, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46])
}

/// {8856F961-340A-11D0-A96B-00C04FD705A2}, `Shell.Explorer.2`.
pub const CLSID_WEB_BROWSER: [u8; 16] = guid(0x8856_F961, 0x340A, 0x11D0, [0xA9, 0x6B, 0x00, 0xC0, 0x4F, 0xD7, 0x05, 0xA2]);
/// {EAB22AC3-30C1-11CF-A7EB-0000C05BAE0B}, `Shell.Explorer.1`.
pub const CLSID_WEB_BROWSER_V1: [u8; 16] = guid(0xEAB2_2AC3, 0x30C1, 0x11CF, [0xA7, 0xEB, 0x00, 0x00, 0xC0, 0x5B, 0xAE, 0x0B]);

const IID_IUNKNOWN: [u8; 16] = ole(0);
const IID_IOLE_OBJECT: [u8; 16] = ole(0x112);
const IID_IOLE_WINDOW: [u8; 16] = ole(0x114);
const IID_IOLE_IN_PLACE_OBJECT: [u8; 16] = ole(0x113);
const IID_IOLE_IN_PLACE_ACTIVE_OBJECT: [u8; 16] = ole(0x117);
const IID_IOLE_IN_PLACE_SITE: [u8; 16] = ole(0x119);
const IID_IDISPATCH: [u8; 16] = ole(0x0002_0400);
const IID_IWEB_BROWSER_APP: [u8; 16] = ole(0x0002_DF05);
const IID_IWEB_BROWSER: [u8; 16] = guid(0xEAB2_2AC1, 0x30C1, 0x11CF, [0xA7, 0xEB, 0x00, 0x00, 0xC0, 0x5B, 0xAE, 0x0B]);
const IID_IWEB_BROWSER2: [u8; 16] = guid(0xD30C_1661, 0xCDAF, 0x11D0, [0x8A, 0x3E, 0x00, 0xC0, 0x4F, 0xC9, 0xE2, 0x6E]);

/// Whether `clsid` is the WebBrowser control.
pub fn is_web_browser(clsid: &[u8]) -> bool {
    clsid == CLSID_WEB_BROWSER || clsid == CLSID_WEB_BROWSER_V1
}

/// `IOleObject`'s methods, with their argument counts (`this` included).
const OLE_OBJECT: &[(&str, usize)] = &[
    ("WebOle_QueryInterface", 3),
    ("WebOle_AddRef", 1),
    ("WebOle_Release", 1),
    ("WebOle_SetClientSite", 2),
    ("WebOle_GetClientSite", 2),
    ("WebOle_SetHostNames", 3),
    ("WebOle_Close", 2),
    ("WebOle_SetMoniker", 3),
    ("WebOle_GetMoniker", 4),
    ("WebOle_InitFromData", 4),
    ("WebOle_GetClipboardData", 3),
    ("WebOle_DoVerb", 7),
    ("WebOle_EnumVerbs", 2),
    ("WebOle_Update", 1),
    ("WebOle_IsUpToDate", 1),
    ("WebOle_GetUserClassID", 2),
    ("WebOle_GetUserType", 3),
    ("WebOle_SetExtent", 3),
    ("WebOle_GetExtent", 3),
    ("WebOle_Advise", 3),
    ("WebOle_Unadvise", 2),
    ("WebOle_EnumAdvise", 2),
    ("WebOle_GetMiscStatus", 3),
    ("WebOle_SetColorScheme", 2),
];

/// `IWebBrowser2`'s methods (`IDispatch`'s, `IWebBrowser`'s and
/// `IWebBrowserApp`'s first), with their argument counts. `PutProperty`
/// takes a VARIANT by value: four slots.
const WEB_BROWSER2: &[(&str, usize)] = &[
    ("WebBrowser2_QueryInterface", 3),
    ("WebBrowser2_AddRef", 1),
    ("WebBrowser2_Release", 1),
    ("WebBrowser2_GetTypeInfoCount", 2),
    ("WebBrowser2_GetTypeInfo", 4),
    ("WebBrowser2_GetIDsOfNames", 6),
    ("WebBrowser2_Invoke", 9),
    // IWebBrowser
    ("WebBrowser2_GoBack", 1),
    ("WebBrowser2_GoForward", 1),
    ("WebBrowser2_GoHome", 1),
    ("WebBrowser2_GoSearch", 1),
    ("WebBrowser2_Navigate", 6),
    ("WebBrowser2_Refresh", 1),
    ("WebBrowser2_Refresh2", 2),
    ("WebBrowser2_Stop", 1),
    ("WebBrowser2_get_Application", 2),
    ("WebBrowser2_get_Parent", 2),
    ("WebBrowser2_get_Container", 2),
    ("WebBrowser2_get_Document", 2),
    ("WebBrowser2_get_TopLevelContainer", 2),
    ("WebBrowser2_get_Type", 2),
    ("WebBrowser2_get_Left", 2),
    ("WebBrowser2_put_Left", 2),
    ("WebBrowser2_get_Top", 2),
    ("WebBrowser2_put_Top", 2),
    ("WebBrowser2_get_Width", 2),
    ("WebBrowser2_put_Width", 2),
    ("WebBrowser2_get_Height", 2),
    ("WebBrowser2_put_Height", 2),
    ("WebBrowser2_get_LocationName", 2),
    ("WebBrowser2_get_LocationURL", 2),
    ("WebBrowser2_get_Busy", 2),
    // IWebBrowserApp
    ("WebBrowser2_Quit", 1),
    ("WebBrowser2_ClientToWindow", 3),
    ("WebBrowser2_PutProperty", 6),
    ("WebBrowser2_GetProperty", 3),
    ("WebBrowser2_get_Name", 2),
    ("WebBrowser2_get_HWND", 2),
    ("WebBrowser2_get_FullName", 2),
    ("WebBrowser2_get_Path", 2),
    ("WebBrowser2_get_Visible", 2),
    ("WebBrowser2_put_Visible", 2),
    ("WebBrowser2_get_StatusBar", 2),
    ("WebBrowser2_put_StatusBar", 2),
    ("WebBrowser2_get_StatusText", 2),
    ("WebBrowser2_put_StatusText", 2),
    ("WebBrowser2_get_ToolBar", 2),
    ("WebBrowser2_put_ToolBar", 2),
    ("WebBrowser2_get_MenuBar", 2),
    ("WebBrowser2_put_MenuBar", 2),
    ("WebBrowser2_get_FullScreen", 2),
    ("WebBrowser2_put_FullScreen", 2),
    // IWebBrowser2
    ("WebBrowser2_Navigate2", 6),
    ("WebBrowser2_QueryStatusWB", 3),
    ("WebBrowser2_ExecWB", 5),
    ("WebBrowser2_ShowBrowserBar", 4),
    ("WebBrowser2_get_ReadyState", 2),
    ("WebBrowser2_get_Offline", 2),
    ("WebBrowser2_put_Offline", 2),
    ("WebBrowser2_get_Silent", 2),
    ("WebBrowser2_put_Silent", 2),
    ("WebBrowser2_get_RegisterAsBrowser", 2),
    ("WebBrowser2_put_RegisterAsBrowser", 2),
    ("WebBrowser2_get_RegisterAsDropTarget", 2),
    ("WebBrowser2_put_RegisterAsDropTarget", 2),
    ("WebBrowser2_get_TheaterMode", 2),
    ("WebBrowser2_put_TheaterMode", 2),
    ("WebBrowser2_get_AddressBar", 2),
    ("WebBrowser2_put_AddressBar", 2),
    ("WebBrowser2_get_Resizable", 2),
    ("WebBrowser2_put_Resizable", 2),
];

/// `IOleInPlaceObject`'s methods (`IOleWindow`'s first).
const IN_PLACE_OBJECT: &[(&str, usize)] = &[
    ("WebInPlace_QueryInterface", 3),
    ("WebInPlace_AddRef", 1),
    ("WebInPlace_Release", 1),
    ("WebInPlace_GetWindow", 2),
    ("WebInPlace_ContextSensitiveHelp", 2),
    ("WebInPlace_InPlaceDeactivate", 1),
    ("WebInPlace_UIDeactivate", 1),
    ("WebInPlace_SetObjectRects", 3),
    ("WebInPlace_ReactivateAndUndo", 1),
];

/// `IOleInPlaceActiveObject`'s methods (`IOleWindow`'s first).
const IN_PLACE_ACTIVE: &[(&str, usize)] = &[
    ("WebActive_QueryInterface", 3),
    ("WebActive_AddRef", 1),
    ("WebActive_Release", 1),
    ("WebActive_GetWindow", 2),
    ("WebActive_ContextSensitiveHelp", 2),
    ("WebActive_TranslateAccelerator", 2),
    ("WebActive_OnFrameWindowActivate", 2),
    ("WebActive_OnDocWindowActivate", 2),
    ("WebActive_ResizeBorder", 4),
    ("WebActive_EnableModeless", 2),
];

/// The non-delegating inner `IUnknown` when an outer control aggregates it.
const INNER_UNKNOWN: &[(&str, usize)] = &[
    ("WebUnk_QueryInterface", 3),
    ("WebUnk_AddRef", 1),
    ("WebUnk_Release", 1),
];

/// The interfaces, in the order of their pointers in the object.
const INTERFACES: [&[(&str, usize)]; 5] = [OLE_OBJECT, WEB_BROWSER2, IN_PLACE_OBJECT, IN_PLACE_ACTIVE, INNER_UNKNOWN];

/// Every method, for the guest-callable entry points.
pub fn methods() -> impl Iterator<Item = &'static &'static str> {
    INTERFACES.into_iter().flatten().map(|(name, _)| name)
}

pub fn arg_count(name: &str) -> Option<usize> {
    INTERFACES.into_iter().flatten().find(|(n, _)| *n == name).map(|&(_, count)| count)
}

/// Which interface pointer of the object a method's `this` is.
fn interface_index(prefix: &str) -> u32 {
    match prefix {
        "WebBrowser2" => 1,
        "WebInPlace" => 2,
        "WebActive" => 3,
        "WebUnk" => 4,
        _ => 0,
    }
}

/// The WebBrowser controls (CLSID_WebBrowser), by guest address: the
/// process's (`SharedState::ext`).
pub type Browsers = std::collections::HashMap<u32, Browser>;

/// A control's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Browser {
    refs: u32,
    /// The outer `IUnknown` when aggregated (#2580), or 0.
    outer: u64,
    /// The container's `IOleClientSite`, held with a reference (whole: a
    /// 64-bit program's may be above 4 GiB, #1653).
    site: u64,
    /// The window it is active in (DoVerb), and where in it.
    window: u32,
    rect: [i32; 4],
    /// The last address it was told to go to.
    pub location: String,
    silent: bool,
    visible: bool,
    offline: bool,
    /// The note shown in its place (a static control), while active.
    note: u32,
    /// Active in place (DoVerb), until closed.
    active: bool,
}

fn names_of(table: &[(&'static str, usize)]) -> Vec<&'static str> {
    table.iter().map(|(name, _)| *name).collect()
}

/// A new control with no reference yet; its address.
fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    let size = memory.ptr_size();
    let object = ctx.shared.borrow_mut().heap.alloc(INTERFACES.len() as u32 * size)?;
    for (index, table) in INTERFACES.iter().enumerate() {
        crate::win32::set_vtable(ctx, memory, object + index as u32 * size, &names_of(table));
    }
    ctx.shared.borrow_mut().ext.get_mut::<Browsers>().insert(object, Browser { visible: true, ..Browser::default() });
    Some(object)
}

/// The interface of `object` that `iid` asks for, if it has it.
fn interface(memory: &dyn GuestMemory, object: u32, iid: &[u8]) -> Option<u32> {
    if iid == IID_IUNKNOWN || iid == IID_IOLE_OBJECT {
        Some(object)
    } else if iid == IID_IDISPATCH || iid == IID_IWEB_BROWSER || iid == IID_IWEB_BROWSER_APP || iid == IID_IWEB_BROWSER2 {
        Some(object + memory.ptr_size())
    } else if iid == IID_IOLE_WINDOW || iid == IID_IOLE_IN_PLACE_OBJECT {
        Some(object + 2 * memory.ptr_size())
    } else if iid == IID_IOLE_IN_PLACE_ACTIVE_OBJECT {
        Some(object + 3 * memory.ptr_size())
    } else {
        None
    }
}

/// Call IUnknown method `slot` (1 AddRef, 2 Release) of a guest object,
/// through its whole vtable and method addresses.
fn unknown_call(memory: &mut dyn GuestMemory, object: impl Into<u64>, slot: u32) {
    let _ = crate::win32::clipboard::com_call_wide(memory, object.into(), slot, &[]);
}

/// `CoCreateInstance` or `OleCreate` of the control: the interface `iid`
/// names in `*out` (its non-delegating inner `IUnknown` when aggregated,
/// #2580). A client site (OleCreate's) is given to it first.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, outer: u64, iid: &[u8], site: u64, out: u32) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let _ = memory.write_ptr(out, 0);
    if outer != 0 && iid != IID_IUNKNOWN {
        return CLASS_E_NOAGGREGATION;
    }
    let Some(object) = new_object(ctx, memory) else {
        return E_OUTOFMEMORY;
    };
    let pointer = if outer != 0 { Some(object + 4 * memory.ptr_size()) } else { interface(memory, object, iid) };
    let Some(pointer) = pointer else {
        ctx.shared.borrow_mut().ext.get_mut::<Browsers>().remove(&object);
        ctx.shared.borrow_mut().heap.free(object);
        return E_NOINTERFACE;
    };
    if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
        browser.refs = 1;
        browser.outer = outer;
    }
    if site != 0 {
        set_client_site(ctx, memory, object, site);
    }
    let _ = memory.write_ptr(out, u64::from(pointer));
    if std::env::var_os("OTW_TRACE_COM").is_some() {
        eprintln!("[com] WebBrowser control {object:#x} made (no web engine: its pages are not drawn)");
    }
    S_OK
}

/// Hold `site` (or none), letting go of the one held before.
fn set_client_site(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, site: u64) {
    unknown_call(memory, site, 1);
    let before = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object).map(|b| std::mem::replace(&mut b.site, site)).unwrap_or(0);
    unknown_call(memory, before, 2);
}

/// What the control shows where the page would be.
pub const NOTE: &str = "This page cannot be shown: OTW has no web browser engine yet. The program goes on without it.";

/// Call a USER32 function of the subsystem's.
fn user32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let name = crate::kernel::pe::ImportName::ByName(name.into());
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &name, args, 0).map_or(0, |o| o.value)
}

/// The static control saying why the page is not there: a child of
/// `window`, its text centred across `rect`, the middle of it.
fn note_params(window: u32, rect: [i32; 4]) -> crate::win32::user::CreateParams {
    const WS_CHILD: u32 = 0x4000_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const SS_CENTER: u32 = 0x1;
    let width = (rect[2] - rect[0]).max(200);
    let height = (rect[3] - rect[1]).max(80);
    crate::win32::user::CreateParams {
        class: "Static".into(),
        title: NOTE.as_bytes().to_vec(),
        style: WS_CHILD | WS_VISIBLE | SS_CENTER,
        x: rect[0] + 16,
        y: rect[1] + height / 2 - 20,
        width: width - 32,
        height: 40,
        parent: window,
        ..Default::default()
    }
}

/// Show the note in `window`; its handle (0 if none was made).
fn show_note(ctx: &ApiContext, memory: &mut dyn GuestMemory, window: u32, rect: [i32; 4]) -> u32 {
    let note = crate::win32::user::create_window(ctx, memory, note_params(window, rect));
    // In DEFAULT_GUI_FONT, not the System font of a control without one (#549).
    crate::win32::controls::use_default_gui_font(ctx, note);
    note
}

/// Call method `index` of a guest COM object (`this` first), the object,
/// its vtable and the method at their whole addresses (#1653).
fn guest_method(memory: &mut dyn GuestMemory, object: impl Into<u64>, index: u32, args: &[u32]) -> Option<u32> {
    crate::win32::clipboard::com_call(memory, object, index, args)
}

/// Activation in place, as the control does it: the container's
/// `IOleInPlaceSite` is asked (CanInPlaceActivate) and told
/// (OnInPlaceActivate). Mozilla's plug-in takes `IOleInPlaceObject` and
/// `IOleInPlaceActiveObject` there, and sizes the control through them.
fn activate_in_place(ctx: &ApiContext, memory: &mut dyn GuestMemory, site: u64) {
    if site == 0 {
        return;
    }
    let scratch = ctx.shared.borrow_mut().heap.alloc(16 + 8).unwrap_or(0);
    if scratch == 0 {
        return;
    }
    let _ = memory.write_bytes(scratch, &IID_IOLE_IN_PLACE_SITE);
    let _ = memory.write_ptr(scratch + 16, 0);
    // IUnknown::QueryInterface
    if guest_method(memory, site, 0, &[scratch, scratch + 16]) == Some(S_OK) {
        let in_place_site = memory.read_ptr(scratch + 16).unwrap_or(0);
        if in_place_site != 0 {
            // CanInPlaceActivate (5), OnInPlaceActivate (6), Release (2).
            if guest_method(memory, in_place_site, 5, &[]) == Some(S_OK) {
                let _ = guest_method(memory, in_place_site, 6, &[]);
            }
            let _ = guest_method(memory, in_place_site, 2, &[]);
        }
    }
    ctx.shared.borrow_mut().heap.free(scratch);
}

/// The control's address, from any of its interface pointers.
fn object_of(ctx: &ApiContext, this: u32, index: u32, size: u32) -> Option<u32> {
    let object = this.wrapping_sub(index * size);
    ctx.shared.borrow().ext.get::<Browsers>().contains_key(&object).then_some(object)
}

/// A wide string from a guest BSTR or `LPCWSTR`, at its whole address
/// (a 64-bit program's may be above 4 GiB, #1668).
fn wide_text(memory: &mut dyn GuestMemory, va: u64) -> String {
    match u32::try_from(va) {
        Ok(0) => String::new(),
        Ok(low) => String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, low)),
        Err(_) => crate::win32::nt6::typeinfo::wide_at(memory, va),
    }
}

/// A RECT of the program's at its whole address.
fn rect_at(memory: &mut dyn GuestMemory, va: u64) -> Vec<i32> {
    let bytes = memory.read_bytes_at(va, 16).unwrap_or_else(|| vec![0; 16]);
    bytes.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// A DWORD written at the program's whole address.
fn put32(memory: &mut dyn GuestMemory, va: u64, value: u32) {
    let _ = memory.write_bytes_at(va, &value.to_le_bytes());
}

/// A VARIANT_BOOL.
fn variant_bool(value: bool) -> u32 {
    if value {
        VARIANT_TRUE
    } else {
        0
    }
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let size = memory.ptr_size();
    let (interface_name, method) = name.split_once('_')?;
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    // The program's objects and out pointers whole: a 64-bit program's may
    // be above 4 GiB (#1653).
    let wide = crate::win32::x64::whole_args(ctx, &args[..count.min(args.len())]);
    let whole = |i: usize| wide.get(i).copied().unwrap_or(0);
    let Some(object) = object_of(ctx, arg(0), interface_index(interface_name), size) else {
        return Some(ApiOutcome::new(E_NOINTERFACE, count));
    };
    use crate::win32::nt6::typeinfo::write_ptr;
    let put = |memory: &mut dyn GuestMemory, value: u32| {
        if whole(1) == 0 {
            return E_POINTER;
        }
        put32(memory, whole(1), value);
        S_OK
    };
    let outer = ctx.shared.borrow().ext.get::<Browsers>().get(&object).map_or(0, |b| b.outer);
    let inner_unknown = interface_name == "WebUnk";
    if !inner_unknown && outer != 0 && matches!(method, "QueryInterface" | "AddRef" | "Release") {
        let delegated = match method {
            "QueryInterface" => match crate::win32::clipboard::com_call_wide(memory, outer, 0, &[whole(1), whole(2)]) {
                Some(hr) => hr,
                None => {
                    if whole(2) != 0 {
                        write_ptr(memory, whole(2), 0);
                    }
                    E_NOINTERFACE
                }
            },
            "AddRef" => crate::win32::clipboard::com_call_wide(memory, outer, 1, &[]).unwrap_or(0),
            _ => crate::win32::clipboard::com_call_wide(memory, outer, 2, &[]).unwrap_or(0),
        };
        return Some(ApiOutcome::new(delegated, count));
    }
    let value = match method {
        "QueryInterface" => {
            if whole(2) == 0 {
                return Some(ApiOutcome::new(E_POINTER, count));
            }
            let iid = memory.read_bytes_at(whole(1), 16).unwrap_or_default();
            if inner_unknown && iid == IID_IUNKNOWN {
                if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                    browser.refs += 1;
                }
                write_ptr(memory, whole(2), u64::from(object + 4 * size));
                S_OK
            } else {
                match interface(memory, object, &iid) {
                    Some(pointer) => {
                        write_ptr(memory, whole(2), u64::from(pointer));
                        if outer != 0 {
                            unknown_call(memory, outer, 1);
                        } else if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                            browser.refs += 1;
                        }
                        S_OK
                    }
                    None => {
                        write_ptr(memory, whole(2), 0);
                        E_NOINTERFACE
                    }
                }
            }
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            let browser = shared.ext.get_mut::<Browsers>().get_mut(&object)?;
            browser.refs += 1;
            browser.refs
        }
        "Release" => {
            // (Out of the map before the program's code runs: the note's
            // DestroyWindow tells its window procedure, which may call the
            // control again, and a Release there ended it a second time.)
            let (refs, gone) = {
                let mut shared = ctx.shared.borrow_mut();
                let browsers = shared.ext.get_mut::<Browsers>();
                let browser = browsers.get_mut(&object)?;
                browser.refs = browser.refs.saturating_sub(1);
                let refs = browser.refs;
                (refs, if refs == 0 { browsers.remove(&object) } else { None })
            };
            if let Some(Browser { site, note, .. }) = gone {
                if note != 0 {
                    user32(ctx, memory, "DestroyWindow", &[note]);
                }
                unknown_call(memory, site, 2);
                ctx.shared.borrow_mut().heap.free(object);
            }
            refs
        }
        // ── IOleObject ──
        "SetClientSite" => {
            set_client_site(ctx, memory, object, whole(1));
            S_OK
        }
        "GetClientSite" => {
            let site = ctx.shared.borrow().ext.get::<Browsers>().get(&object).map_or(0, |b| b.site);
            unknown_call(memory, site, 1);
            if whole(1) != 0 {
                write_ptr(memory, whole(1), site);
            }
            S_OK
        }
        "SetHostNames" | "SetMoniker" | "SetColorScheme" | "Update" => S_OK,
        "IsUpToDate" => S_OK,
        // (save option): it leaves its window.
        "Close" => {
            let note = match ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                Some(browser) => {
                    browser.window = 0;
                    browser.active = false;
                    std::mem::take(&mut browser.note)
                }
                None => 0,
            };
            if note != 0 {
                user32(ctx, memory, "DestroyWindow", &[note]);
            }
            S_OK
        }
        // (verb, message, active site, index, parent window, &rect): shown
        // and active in the window (OLEIVERB_SHOW, _INPLACEACTIVATE,
        // _UIACTIVATE, ...).
        "DoVerb" => {
            let rect = rect_at(memory, whole(6));
            let needs_note = {
                let mut shared = ctx.shared.borrow_mut();
                let browser = shared.ext.get_mut::<Browsers>().get_mut(&object)?;
                browser.window = arg(5);
                if whole(6) != 0 {
                    browser.rect.copy_from_slice(&rect);
                }
                let activate = !browser.active && browser.window != 0;
                browser.active |= activate;
                activate.then_some(browser.rect)
            };
            if let Some(rect) = needs_note {
                let note = show_note(ctx, memory, arg(5), rect);
                if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                    browser.note = note;
                }
                // In place in the container: its site is told
                // (IOleInPlaceSite::CanInPlaceActivate, OnInPlaceActivate),
                // and the container then sizes it (SetObjectRects).
                let site = if whole(3) != 0 { whole(3) } else { ctx.shared.borrow().ext.get::<Browsers>().get(&object).map_or(0, |b| b.site) };
                activate_in_place(ctx, memory, site);
            }
            S_OK
        }
        "GetUserClassID" => {
            let _ = memory.write_bytes_at(whole(1), &CLSID_WEB_BROWSER);
            S_OK
        }
        // (aspect, &status)
        "GetMiscStatus" => {
            put32(memory, whole(2), MISC_STATUS);
            S_OK
        }
        // (aspect, &SIZEL): its size in HIMETRIC, from its rectangle.
        "SetExtent" => S_OK,
        "GetExtent" => {
            let rect = ctx.shared.borrow().ext.get::<Browsers>().get(&object).map_or([0; 4], |b| b.rect);
            // 96 pixels an inch, 2540 HIMETRIC.
            let himetric = |pixels: i32| (pixels.max(0) as u32) * 2540 / 96;
            put32(memory, whole(2), himetric(rect[2] - rect[0]));
            put32(memory, whole(2) + 4, himetric(rect[3] - rect[1]));
            S_OK
        }
        "GetMoniker" | "InitFromData" | "GetClipboardData" | "EnumVerbs" | "GetUserType" | "Advise" | "Unadvise"
        | "EnumAdvise" => {
            // Outputs are cleared: (…, &out) last.
            if matches!(method, "GetMoniker" | "GetClipboardData" | "EnumVerbs" | "GetUserType" | "EnumAdvise") {
                write_ptr(memory, whole(count - 1), 0);
            }
            if method == "Advise" {
                put32(memory, whole(2), 0);
            }
            if method == "GetClipboardData" {
                OLE_E_NOTRUNNING
            } else {
                E_NOTIMPL
            }
        }
        // ── IOleWindow, IOleInPlaceObject, IOleInPlaceActiveObject ──
        // (&HWND): the window it shows in (its note's).
        "GetWindow" => {
            let window = ctx.shared.borrow().ext.get::<Browsers>().get(&object).map_or(0, |b| if b.note != 0 { b.note } else { b.window });
            write_ptr(memory, whole(1), u64::from(window));
            if window == 0 {
                E_FAIL
            } else {
                S_OK
            }
        }
        "ContextSensitiveHelp" | "ReactivateAndUndo" => E_NOTIMPL,
        "InPlaceDeactivate" | "UIDeactivate" | "OnFrameWindowActivate" | "OnDocWindowActivate" | "ResizeBorder" | "EnableModeless" => S_OK,
        // (&position, &clip): where in its window it is; the note follows.
        "SetObjectRects" => {
            let rect = rect_at(memory, whole(1));
            let note = {
                let mut shared = ctx.shared.borrow_mut();
                let browser = shared.ext.get_mut::<Browsers>().get_mut(&object)?;
                if whole(1) != 0 {
                    browser.rect.copy_from_slice(&rect);
                }
                (browser.note, browser.window, browser.rect)
            };
            if note.0 != 0 {
                let p = note_params(note.1, note.2);
                user32(ctx, memory, "MoveWindow", &[note.0, p.x as u32, p.y as u32, p.width as u32, p.height as u32, 1]);
            }
            S_OK
        }
        // (&message): no keys of its own (S_FALSE: the container's).
        "TranslateAccelerator" => 1,
        // ── IDispatch ──
        "GetTypeInfoCount" => put(memory, 0),
        "GetTypeInfo" | "GetIDsOfNames" | "Invoke" => E_NOTIMPL,
        // ── IWebBrowser2 ──
        // (address, &flags, &frame, &post data, &headers): the page is not
        // drawn; it is where the control is.
        "Navigate" => {
            let url = wide_text(memory, whole(1));
            if std::env::var_os("OTW_TRACE_COM").is_some() {
                eprintln!("[com] WebBrowser control {object:#x} goes to {url} (not drawn)");
            }
            if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                browser.location = url;
            }
            S_OK
        }
        // (&VARIANT address, ...): a string address (VT_BSTR).
        "Navigate2" => {
            let vt = memory.read_bytes_at(whole(1), 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
            if vt == 8 {
                let bstr = crate::win32::nt6::typeinfo::read_ptr(memory, whole(1) + 8);
                let url = wide_text(memory, bstr);
                if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                    browser.location = url;
                }
            }
            S_OK
        }
        "GoBack" | "GoForward" | "GoHome" | "GoSearch" | "Refresh" | "Refresh2" | "Stop" | "Quit" | "ShowBrowserBar" => S_OK,
        "get_Busy" => put(memory, 0),
        "get_ReadyState" => put(memory, READYSTATE_COMPLETE),
        "get_Silent" => {
            let silent = ctx.shared.borrow().ext.get::<Browsers>().get(&object).is_some_and(|b| b.silent);
            put(memory, variant_bool(silent))
        }
        "put_Silent" => {
            if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                browser.silent = arg(1) != 0;
            }
            S_OK
        }
        "get_Visible" => {
            let visible = ctx.shared.borrow().ext.get::<Browsers>().get(&object).is_some_and(|b| b.visible);
            put(memory, variant_bool(visible))
        }
        "put_Visible" => {
            if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                browser.visible = arg(1) != 0;
            }
            S_OK
        }
        "get_Offline" => {
            let offline = ctx.shared.borrow().ext.get::<Browsers>().get(&object).is_some_and(|b| b.offline);
            put(memory, variant_bool(offline))
        }
        "put_Offline" => {
            if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                browser.offline = arg(1) != 0;
            }
            S_OK
        }
        // (&HWND): the window it is shown in.
        "get_HWND" => {
            let window = ctx.shared.borrow().ext.get::<Browsers>().get(&object).map_or(0, |b| b.window);
            if whole(1) == 0 {
                E_POINTER
            } else {
                write_ptr(memory, whole(1), u64::from(window));
                S_OK
            }
        }
        "get_Left" | "get_Top" | "get_Width" | "get_Height" => {
            let rect = ctx.shared.borrow().ext.get::<Browsers>().get(&object).map_or([0; 4], |b| b.rect);
            put(
                memory,
                match method {
                    "get_Left" => rect[0],
                    "get_Top" => rect[1],
                    "get_Width" => rect[2] - rect[0],
                    _ => rect[3] - rect[1],
                } as u32,
            )
        }
        "put_Left" | "put_Top" | "put_Width" | "put_Height" => {
            if let Some(browser) = ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object) {
                let value = arg(1) as i32;
                let r = &mut browser.rect;
                match method {
                    "put_Left" => {
                        r[2] += value - r[0];
                        r[0] = value;
                    }
                    "put_Top" => {
                        r[3] += value - r[1];
                        r[1] = value;
                    }
                    "put_Width" => r[2] = r[0] + value,
                    _ => r[3] = r[1] + value,
                }
            }
            S_OK
        }
        // VARIANT_BOOL properties the control keeps no use for: off.
        "get_RegisterAsBrowser" | "get_RegisterAsDropTarget" | "get_TheaterMode" | "get_AddressBar" | "get_Resizable"
        | "get_StatusBar" | "get_ToolBar" | "get_MenuBar" | "get_FullScreen" => put(memory, 0),
        "put_RegisterAsBrowser" | "put_RegisterAsDropTarget" | "put_TheaterMode" | "put_AddressBar" | "put_Resizable"
        | "put_StatusBar" | "put_StatusText" | "put_ToolBar" | "put_MenuBar" | "put_FullScreen" | "PutProperty" => S_OK,
        // Objects and strings it has none of.
        _ => {
            if count == 2 && whole(1) != 0 {
                write_ptr(memory, whole(1), 0);
            }
            E_NOTIMPL
        }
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

    const IID: u32 = 0x100;
    const OUT: u32 = 0x200;

    fn call<M: GuestMemory>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> u32 {
        dispatch(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn make(ctx: &ApiContext, memory: &mut Sparse, iid: &[u8; 16]) -> (u32, u32) {
        let _ = memory.write_bytes(IID, iid);
        let iid_bytes = memory.read_bytes(IID, 16).unwrap();
        assert_eq!(create(ctx, memory, 0, &iid_bytes, 0, OUT), S_OK);
        let pointer = memory.read_u32(OUT).unwrap();
        let object = *ctx.shared.borrow().ext.get::<Browsers>().keys().next().unwrap();
        (object, pointer)
    }

    #[test]
    fn both_shell_explorer_classes_are_the_control() {
        assert!(is_web_browser(&CLSID_WEB_BROWSER));
        assert!(is_web_browser(&CLSID_WEB_BROWSER_V1));
        assert!(!is_web_browser(&IID_IWEB_BROWSER2));
        // {8856F961-340A-11D0-A96B-00C04FD705A2}
        assert_eq!(crate::win32::shell::guid_text(&CLSID_WEB_BROWSER), "{8856F961-340A-11D0-A96B-00C04FD705A2}");
        assert_eq!(crate::win32::shell::guid_text(&IID_IWEB_BROWSER2), "{D30C1661-CDAF-11D0-8A3E-00C04FC9E26E}");
    }

    /// What Mozilla's WebBrowser plug-in does: OleCreate for IOleObject,
    /// DoVerb in its window, IWebBrowser2 from it, put_Silent, Navigate.
    #[test]
    fn the_nsis_plugins_sequence_succeeds() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let (object, ole_object) = make(&ctx, &mut m, &IID_IOLE_OBJECT);
        assert_eq!(ole_object, object);
        // DoVerb(OLEIVERB_INPLACEACTIVATE, NULL, site, 0, window, &rect)
        let _ = m.write_bytes(0x300, &[0, 0, 0, 0, 0, 0, 0, 0, 0x70, 0x02, 0, 0, 0x40, 0x01, 0, 0]);
        assert_eq!(call(&ctx, &mut m, "WebOle_DoVerb", &[object, (-5i32) as u32, 0, 0, 0, 0x1234, 0x300]), S_OK);
        let _ = m.write_bytes(IID, &IID_IWEB_BROWSER2);
        assert_eq!(call(&ctx, &mut m, "WebOle_QueryInterface", &[object, IID, OUT]), S_OK);
        let browser2 = m.read_u32(OUT).unwrap();
        assert_eq!(browser2, object + 4);
        assert_eq!(call(&ctx, &mut m, "WebBrowser2_put_Silent", &[browser2, VARIANT_TRUE]), S_OK);
        let url: Vec<u8> = "C:\\TEMP\\installing.html".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(0x400, &url);
        assert_eq!(call(&ctx, &mut m, "WebBrowser2_Navigate", &[browser2, 0x400, 0, 0, 0, 0]), S_OK);
        let browser = ctx.shared.borrow().ext.get::<Browsers>()[&object].clone();
        assert_eq!(browser.location, "C:\\TEMP\\installing.html");
        assert_eq!(browser.window, 0x1234);
        assert_eq!(browser.rect, [0, 0, 0x270, 0x140]);
        assert!(browser.silent);
        // get_HWND, get_Width
        assert_eq!(call(&ctx, &mut m, "WebBrowser2_get_HWND", &[browser2, OUT]), S_OK);
        assert_eq!(m.read_u32(OUT), Some(0x1234));
        assert_eq!(call(&ctx, &mut m, "WebBrowser2_get_Width", &[browser2, OUT]), S_OK);
        assert_eq!(m.read_u32(OUT), Some(0x270));
        assert_eq!(call(&ctx, &mut m, "WebBrowser2_get_ReadyState", &[browser2, OUT]), S_OK);
        assert_eq!(m.read_u32(OUT), Some(READYSTATE_COMPLETE));
        // Shutdown: Close, then both pointers released.
        assert_eq!(call(&ctx, &mut m, "WebOle_Close", &[object, 1]), S_OK);
        assert_eq!(call(&ctx, &mut m, "WebBrowser2_Release", &[browser2]), 1);
        assert_eq!(call(&ctx, &mut m, "WebOle_Release", &[object]), 0);
        assert!(ctx.shared.borrow().ext.get::<Browsers>().is_empty());
    }

    /// Active in a window, it shows why the page is not there: a centred
    /// static control across the middle of its rectangle.
    #[test]
    fn its_note_is_a_centred_static_control_in_its_window() {
        let note = note_params(0x1234, [0, 0, 640, 320]);
        assert_eq!(note.class, "Static");
        assert_eq!(note.title, NOTE.as_bytes());
        assert_eq!(note.parent, 0x1234);
        assert_eq!(note.style, 0x5000_0001); // WS_CHILD | WS_VISIBLE | SS_CENTER
        assert_eq!((note.x, note.y, note.width, note.height), (16, 140, 608, 40));
        // A rectangle not yet known (empty): a usable size all the same.
        let note = note_params(0x1234, [0, 0, 0, 0]);
        assert_eq!((note.width, note.height), (168, 40));
    }

    /// Without a window to show it in (DoVerb with none), no note.
    #[test]
    fn without_a_window_there_is_no_note() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let (object, _) = make(&ctx, &mut m, &IID_IOLE_OBJECT);
        assert_eq!(call(&ctx, &mut m, "WebOle_DoVerb", &[object, (-5i32) as u32, 0, 0, 0, 0, 0]), S_OK);
        assert_eq!(ctx.shared.borrow().ext.get::<Browsers>()[&object].note, 0);
        assert_eq!(call(&ctx, &mut m, "WebOle_Close", &[object, 1]), S_OK);
    }

    #[test]
    fn interfaces_it_has_not_are_refused() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        // IPersistStorage {0000010A-...}: the control has none.
        let _ = m.write_bytes(IID, &ole(0x10A));
        let iid = m.read_bytes(IID, 16).unwrap();
        assert_eq!(create(&ctx, &mut m, 0, &iid, 0, OUT), E_NOINTERFACE);
        assert_eq!(m.read_u32(OUT), Some(0));
        assert!(ctx.shared.borrow().ext.get::<Browsers>().is_empty());
        let (object, _) = make(&ctx, &mut m, &IID_IUNKNOWN);
        let _ = m.write_bytes(IID, &ole(0x10A));
        assert_eq!(call(&ctx, &mut m, "WebOle_QueryInterface", &[object, IID, OUT]), E_NOINTERFACE);
        assert_eq!(m.read_u32(OUT), Some(0));
    }

    /// A container's client site in guest memory: its methods' calls are
    /// recorded; QueryInterface gives the site itself.
    #[derive(Default)]
    struct Site {
        memory: std::collections::BTreeMap<u32, u8>,
        calls: Vec<u32>,
    }
    const SITE: u32 = 0x2000;
    const SITE_VTABLE: u32 = 0x3000;
    /// The site's methods' addresses: 0x5000 + 0x10 * slot.
    const fn site_method(slot: u32) -> u32 {
        0x5000 + 0x10 * slot
    }
    impl GuestMemory for Site {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.memory.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.memory.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            let slot = (func - 0x5000) / 0x10;
            self.calls.push(slot);
            if slot == 0 {
                // QueryInterface(this, iid, out): IOleInPlaceSite is the site.
                let iid = self.read_bytes(args[1], 16)?;
                if iid == IID_IOLE_IN_PLACE_SITE {
                    let _ = self.write_u32(args[2], SITE);
                    return Some(S_OK);
                }
                return Some(E_NOINTERFACE);
            }
            Some(S_OK)
        }
    }
    fn site() -> Site {
        let mut m = Site::default();
        let _ = m.write_u32(SITE, SITE_VTABLE);
        for slot in 0..15 {
            let _ = m.write_u32(SITE_VTABLE + 4 * slot, site_method(slot));
        }
        m
    }

    /// DoVerb activates it in place through the container's site, as the
    /// control does: QueryInterface(IOleInPlaceSite), CanInPlaceActivate,
    /// OnInPlaceActivate, Release, once however often it is asked.
    #[test]
    fn activation_tells_the_containers_in_place_site() {
        let ctx = ApiContext::default();
        let mut m = site();
        assert_eq!(create(&ctx, &mut m, 0, &IID_IOLE_OBJECT, SITE.into(), OUT), S_OK);
        let object = m.read_u32(OUT).unwrap();
        m.calls.clear();
        assert_eq!(call(&ctx, &mut m, "WebOle_DoVerb", &[object, (-5i32) as u32, 0, SITE, 0, 0x1234, 0]), S_OK);
        // QueryInterface (0), CanInPlaceActivate (5), OnInPlaceActivate (6), Release (2).
        assert_eq!(m.calls, [0, 5, 6, 2]);
        m.calls.clear();
        assert_eq!(call(&ctx, &mut m, "WebOle_DoVerb", &[object, (-5i32) as u32, 0, SITE, 0, 0x1234, 0]), S_OK);
        assert!(m.calls.is_empty());
    }

    /// What the plug-in does from OnInPlaceActivate on: IOleInPlaceObject
    /// from the control, IOleInPlaceActiveObject from that, SetObjectRects;
    /// TranslateAccelerator for each message of its loop.
    #[test]
    fn its_in_place_interfaces_answer_the_plugins_calls() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let (object, _) = make(&ctx, &mut m, &IID_IOLE_OBJECT);
        let _ = m.write_bytes(IID, &IID_IOLE_IN_PLACE_OBJECT);
        assert_eq!(call(&ctx, &mut m, "WebOle_QueryInterface", &[object, IID, OUT]), S_OK);
        let in_place = m.read_u32(OUT).unwrap();
        assert_eq!(in_place, object + 8);
        let _ = m.write_bytes(IID, &IID_IOLE_IN_PLACE_ACTIVE_OBJECT);
        assert_eq!(call(&ctx, &mut m, "WebInPlace_QueryInterface", &[in_place, IID, OUT]), S_OK);
        let active = m.read_u32(OUT).unwrap();
        assert_eq!(active, object + 12);
        let _ = m.write_bytes(0x300, &[0, 0, 0, 0, 0, 0, 0, 0, 0x10, 0x03, 0, 0, 0x90, 0x01, 0, 0]);
        assert_eq!(call(&ctx, &mut m, "WebInPlace_SetObjectRects", &[in_place, 0x300, 0x300]), S_OK);
        assert_eq!(ctx.shared.borrow().ext.get::<Browsers>()[&object].rect, [0, 0, 0x310, 0x190]);
        assert_eq!(call(&ctx, &mut m, "WebActive_TranslateAccelerator", &[active, 0x400]), 1); // S_FALSE
        // Not yet shown anywhere: no window.
        assert_eq!(call(&ctx, &mut m, "WebInPlace_GetWindow", &[in_place, OUT]), E_FAIL);
        // Released through each interface, as the plug-in's destructor does.
        assert_eq!(call(&ctx, &mut m, "WebActive_Release", &[active]), 2);
        assert_eq!(call(&ctx, &mut m, "WebInPlace_Release", &[in_place]), 1);
        assert_eq!(call(&ctx, &mut m, "WebOle_Release", &[object]), 0);
        assert!(ctx.shared.borrow().ext.get::<Browsers>().is_empty());
    }

    /// Controls that wrap the WebBrowser control aggregate it (#2580):
    /// both classes hand back a non-delegating inner IUnknown whose other
    /// interfaces delegate IUnknown to the outer control, including above
    /// 4 GiB in a 64-bit process.
    #[test]
    fn an_outer_control_aggregates_both_web_browser_classes() {
        use crate::win32::dlls::Dll;
        use crate::win32::nt6::testing::{Calls, High};
        use crate::win32::nt6::typeinfo::read_ptr;
        for clsid in [CLSID_WEB_BROWSER, CLSID_WEB_BROWSER_V1] {
            let ctx = ApiContext::default();
            let mut m = Calls::new(Sparse::new(4));
            let _ = m.write_u32(0x900, 0x910);
            for (slot, addr) in [0x40_1000u32, 0x40_1010, 0x40_1020].into_iter().enumerate() {
                let _ = m.write_u32(0x910 + 4 * slot as u32, addr);
            }
            let _ = m.write_bytes(IID, &IID_IWEB_BROWSER2);
            let _ = m.write_u32(OUT, 0xBEEF);
            assert_eq!(crate::win32::shelllink::DLL.create_instance(&ctx, &mut m, &clsid, 0x900, IID, OUT), Some(CLASS_E_NOAGGREGATION));
            assert_eq!(m.read_u32(OUT), Some(0));

            let _ = m.write_bytes(IID, &IID_IUNKNOWN);
            assert_eq!(crate::win32::shelllink::DLL.create_instance(&ctx, &mut m, &clsid, 0x900, IID, OUT), Some(S_OK));
            let inner = m.read_u32(OUT).unwrap();
            assert!(m.calls.is_empty());

            let _ = m.write_bytes(IID, &IID_IWEB_BROWSER2);
            assert_eq!(call(&ctx, &mut m, "WebUnk_QueryInterface", &[inner, IID, OUT]), S_OK);
            let browser2 = m.read_u32(OUT).unwrap();
            assert_eq!(std::mem::take(&mut m.calls), [(0x40_1010, vec![0x900])]);
            m.result = 4;
            assert_eq!(call(&ctx, &mut m, "WebBrowser2_AddRef", &[browser2]), 4);
            m.result = 3;
            assert_eq!(call(&ctx, &mut m, "WebBrowser2_Release", &[browser2]), 3);
            assert_eq!(std::mem::take(&mut m.calls), [(0x40_1010, vec![0x900]), (0x40_1020, vec![0x900])]);
            assert_eq!(call(&ctx, &mut m, "WebBrowser2_put_Silent", &[browser2, VARIANT_TRUE]), S_OK);
            assert_eq!(call(&ctx, &mut m, "WebUnk_Release", &[inner]), 0);
            assert!(ctx.shared.borrow().ext.get::<Browsers>().is_empty());
        }

        // 64-bit: outer unknown, its vtable, its methods, IID and OUT all above 4 GiB.
        const HIGH_OUTER: u64 = 0x2_0000_5000;
        const IID_AT: u64 = 0x2_0000_6000;
        const HIGH_OUT: u64 = 0x2_0000_7000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        let outer_vt = [0x3_0000_0100u64, 0x3_0000_0110, 0x3_0000_0120];
        m.object(HIGH_OUTER, 0x2_0000_5100, &outer_vt);
        m.answers.push((outer_vt[0], 2, HIGH_OUTER));
        assert_eq!(create(&ctx, &mut m, HIGH_OUTER, &IID_IOLE_OBJECT, 0, OUT), CLASS_E_NOAGGREGATION);
        assert_eq!(create(&ctx, &mut m, HIGH_OUTER, &IID_IUNKNOWN, 0, OUT), S_OK);
        let inner = read_ptr(&mut m, OUT.into());
        let call64 = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&v| v as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || call(&ctx, m, name, &narrow))
        };
        for (iid, prefix) in [
            (IID_IOLE_OBJECT, "WebOle"),
            (IID_IWEB_BROWSER2, "WebBrowser2"),
            (IID_IOLE_IN_PLACE_OBJECT, "WebInPlace"),
            (IID_IOLE_IN_PLACE_ACTIVE_OBJECT, "WebActive"),
        ] {
            let _ = m.write_bytes_at(IID_AT, &iid);
            assert_eq!(call64(&mut m, "WebUnk_QueryInterface", &[inner, IID_AT, HIGH_OUT]), S_OK);
            let face = read_ptr(&mut m, HIGH_OUT);
            assert_eq!(m.take_calls(), [(outer_vt[1], vec![HIGH_OUTER])]);
            let _ = m.write_bytes_at(IID_AT, &IID_IUNKNOWN);
            assert_eq!(call64(&mut m, &format!("{prefix}_QueryInterface"), &[face, IID_AT, HIGH_OUT + 8]), S_OK);
            assert_eq!(read_ptr(&mut m, HIGH_OUT + 8), HIGH_OUTER);
            assert_eq!(call64(&mut m, &format!("{prefix}_AddRef"), &[face]), 0);
            assert_eq!(call64(&mut m, &format!("{prefix}_Release"), &[face]), 0);
            assert_eq!(
                m.take_calls(),
                [(outer_vt[0], vec![HIGH_OUTER, IID_AT, HIGH_OUT + 8]), (outer_vt[1], vec![HIGH_OUTER]), (outer_vt[2], vec![HIGH_OUTER])]
            );
        }
        assert_eq!(call64(&mut m, "WebUnk_Release", &[inner]), 0);
        assert!(m.take_calls().is_empty());
    }

    /// A program whose window procedure for the note calls the control
    /// again (AddRef, Release) as the note's window goes.
    struct Again {
        memory: Sparse,
        ctx: ApiContext,
        object: u32,
        /// Of each call as the window went: whether the control was there
        /// still, and what its AddRef and Release answered.
        seen: Vec<(bool, u32, u32)>,
    }
    impl GuestMemory for Again {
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
            self.memory.ptr_size()
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            self.call_guest_at(func.into(), &wide).map(|value| value as u32)
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            self.call_guest(func, args)
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.call_guest_at(func.into(), args)
        }
        fn call_guest_at(&mut self, _func: u64, args: &[u64]) -> Option<u64> {
            const WM_DESTROY: u64 = 2;
            // (A bound: a control that ended again and again would not stop.)
            if args.get(1) == Some(&WM_DESTROY) && self.seen.len() < 4 {
                let (ctx, object) = (self.ctx.clone(), self.object);
                let there = ctx.shared.borrow().ext.get::<Browsers>().contains_key(&object);
                self.seen.push((there, 0, 0));
                let at = self.seen.len() - 1;
                let answers = (call(&ctx, self, "WebOle_AddRef", &[object]), call(&ctx, self, "WebOle_Release", &[object]));
                (self.seen[at].1, self.seen[at].2) = answers;
            }
            Some(0)
        }
    }

    /// The last Release takes the control away before its note's window
    /// goes, whose messages run the program's code (#2580): a Release there
    /// finds no control, and does not end it a second time.
    #[test]
    fn a_control_called_again_as_its_window_goes_ends_once() {
        for size in [4, 8] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = size == 8;
            let mut m = Again { memory: Sparse::new(size), ctx: ctx.clone(), object: 0, seen: Vec::new() };
            assert_eq!(create(&ctx, &mut m, 0, &IID_IOLE_OBJECT, 0, OUT), S_OK);
            let object = m.read_u32(OUT).unwrap();
            m.object = object;
            // The note, its window procedure the program's.
            let note = 0x7000;
            let window = crate::win32::GuestWindow { hwnd: note, class: "Static".into(), wndproc: 0x40_1000, ..Default::default() };
            ctx.shared.borrow_mut().gui.windows.push(window);
            ctx.shared.borrow_mut().ext.get_mut::<Browsers>().get_mut(&object).unwrap().note = note;
            assert_eq!(call(&ctx, &mut m, "WebOle_Release", &[object]), 0);
            assert_eq!(m.seen, [(false, E_NOINTERFACE, E_NOINTERFACE)], "{size}");
            assert!(ctx.shared.borrow().ext.get::<Browsers>().is_empty());
        }
    }

    #[test]
    fn every_method_has_an_argument_count_and_the_tables_have_windows_order() {
        for name in methods() {
            assert!(arg_count(name).is_some(), "{name}");
        }
        // IOleInPlaceObject: SetObjectRects at 7; IOleInPlaceActiveObject:
        // TranslateAccelerator at 5.
        assert_eq!(IN_PLACE_OBJECT[7].0, "WebInPlace_SetObjectRects");
        assert_eq!(IN_PLACE_ACTIVE[5].0, "WebActive_TranslateAccelerator");
        // IOleObject: 24 methods, DoVerb the 12th.
        assert_eq!(OLE_OBJECT.len(), 24);
        assert_eq!(OLE_OBJECT[11].0, "WebOle_DoVerb");
        // IWebBrowser2: Navigate at 11, Quit at 32, Navigate2 at 52,
        // put_Silent at 60, 71 in all.
        assert_eq!(WEB_BROWSER2[11].0, "WebBrowser2_Navigate");
        assert_eq!(WEB_BROWSER2[32].0, "WebBrowser2_Quit");
        assert_eq!(WEB_BROWSER2[52].0, "WebBrowser2_Navigate2");
        assert_eq!(WEB_BROWSER2[60].0, "WebBrowser2_put_Silent");
        assert_eq!(WEB_BROWSER2.len(), 71);
    }

    #[test]
    fn a_64_bit_programs_methods_above_4_gib_are_called_at_their_whole_address() {
        // #271: the methods of the program's objects (its site, IUnknown)
        // were called at the low 32 bits of their addresses.
        use crate::win32::nt6::testing::{Calls, HIGH};
        let mut memory = Calls::new(Sparse::new(8));
        let (object, vtable) = (0x100u32, 0x200u32);
        memory.write_u64(object, u64::from(vtable)).unwrap();
        for slot in 0..4 {
            memory.write_u64(vtable + slot * 8, HIGH + u64::from(slot) * 0x10).unwrap();
        }
        unknown_call(&mut memory, object, 2);
        assert_eq!(guest_method(&mut memory, object, 3, &[7]), Some(0));
        assert_eq!(memory.calls, vec![(HIGH + 0x20, vec![0x100]), (HIGH + 0x30, vec![0x100, 7])]);
        // A 32-bit program's, as before.
        let mut memory = Calls::new(Sparse::new(4));
        memory.write_u32(object, vtable).unwrap();
        memory.write_u32(vtable + 8, 0x40_1000).unwrap();
        unknown_call(&mut memory, object, 2);
        assert_eq!(memory.calls, vec![(0x40_1000, vec![0x100])]);
    }

    /// A 64-bit container's client site, IID and out pointers on its heap
    /// above 4 GiB (#1653): OleCreate's site kept and held whole, the
    /// control's QueryInterface and GetClientSite writing at the whole out
    /// pointers, SetClientSite(NULL) releasing the whole site.
    #[test]
    fn a_64_bit_container_s_site_and_out_pointers_above_4_gib_are_used_whole() {
        use crate::win32::nt6::testing::High;
        use crate::win32::nt6::typeinfo::read_ptr;
        const HIGH_SITE: u64 = 0x2_0000_2000;
        const IID_AT: u64 = 0x2_0000_1000;
        const HIGH_OUT: u64 = 0x2_0000_3000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        let site: Vec<u64> = (0..4).map(|i| 0x3_0000_0000 + 0x10 * i).collect();
        m.object(HIGH_SITE, 0x2_0000_2100, &site);
        assert_eq!(create(&ctx, &mut m, 0, &IID_IOLE_OBJECT, HIGH_SITE, OUT), S_OK);
        assert_eq!(m.take_calls(), [(site[1], vec![HIGH_SITE])], "AddRef of the whole site");
        let object = read_ptr(&mut m, OUT.into()) as u32;
        let call64 = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || call(&ctx, m, name, &narrow))
        };
        let _ = m.write_bytes_at(IID_AT, &IID_IWEB_BROWSER2);
        assert_eq!(call64(&mut m, "WebOle_QueryInterface", &[object.into(), IID_AT, HIGH_OUT]), S_OK);
        assert_eq!(read_ptr(&mut m, HIGH_OUT), u64::from(object + 8));
        assert_eq!(call64(&mut m, "WebOle_GetClientSite", &[object.into(), HIGH_OUT + 8]), S_OK);
        assert_eq!(read_ptr(&mut m, HIGH_OUT + 8), HIGH_SITE);
        assert_eq!(m.read_bytes(HIGH_OUT as u32, 16), Some(vec![0; 16]), "nothing at the low halves");
        m.take_calls();
        assert_eq!(call64(&mut m, "WebOle_SetClientSite", &[object.into(), 0]), S_OK);
        assert_eq!(m.take_calls(), [(site[2], vec![HIGH_SITE])], "Release of the whole site");
    }

    /// The control's other methods' pointers in a 64-bit process, above
    /// 4 GiB (#1668): the RECTs read, the addresses and the VARIANT read,
    /// the out values written, each at its whole address.
    #[test]
    fn a_64_bit_containers_rects_strings_and_outs_above_4_gib_are_used_whole() {
        use crate::win32::nt6::testing::High;
        use crate::win32::nt6::typeinfo::read_ptr;
        const RECT: u64 = 0x2_0000_1000;
        const URL: u64 = 0x2_0000_2000;
        const VARIANT: u64 = 0x2_0000_3000;
        const HIGH_OUT: u64 = 0x2_0000_4000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        assert_eq!(create(&ctx, &mut m, 0, &IID_IOLE_OBJECT, 0, OUT), S_OK);
        let object = u64::from(read_ptr(&mut m, OUT.into()) as u32);
        let (browser, in_place) = (object + 8, object + 16);
        let call64 = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || call(&ctx, m, name, &narrow))
        };
        let rect: Vec<u8> = [10i32, 20, 106, 116].iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = m.write_bytes_at(RECT, &rect);
        assert_eq!(call64(&mut m, "WebInPlace_SetObjectRects", &[in_place, RECT, RECT]), S_OK);
        // 96 pixels are 2540 HIMETRIC.
        assert_eq!(call64(&mut m, "WebOle_GetExtent", &[object, 1, HIGH_OUT]), S_OK);
        assert_eq!(m.read_bytes_at(HIGH_OUT, 8), Some([2540u32, 2540].iter().flat_map(|v| v.to_le_bytes()).collect()));
        assert_eq!(call64(&mut m, "WebBrowser2_get_ReadyState", &[browser, HIGH_OUT + 8]), S_OK);
        assert_eq!(m.read_bytes_at(HIGH_OUT + 8, 4), Some(READYSTATE_COMPLETE.to_le_bytes().to_vec()));
        let _ = m.write_bytes_at(HIGH_OUT + 16, &[0xAA; 8]);
        assert_eq!(call64(&mut m, "WebInPlace_GetWindow", &[in_place, HIGH_OUT + 16]), E_FAIL);
        assert_eq!(m.read_bytes_at(HIGH_OUT + 16, 8), Some(vec![0; 8]), "no window, written whole");
        assert_eq!(call64(&mut m, "WebOle_GetUserClassID", &[object, HIGH_OUT + 24]), S_OK);
        assert_eq!(m.read_bytes_at(HIGH_OUT + 24, 16), Some(CLSID_WEB_BROWSER.to_vec()));
        let units = |text: &str| -> Vec<u8> { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
        let _ = m.write_bytes_at(URL, &units("about:blank"));
        assert_eq!(call64(&mut m, "WebBrowser2_Navigate", &[browser, URL, 0, 0, 0, 0]), S_OK);
        let location = || ctx.shared.borrow().ext.get::<Browsers>()[&(object as u32)].location.clone();
        assert_eq!(location(), "about:blank");
        // VARIANT { VT_BSTR, ..., bstrVal } with its string above 4 GiB too.
        let _ = m.write_bytes_at(URL + 0x100, &units("http://example.test/"));
        let _ = m.write_bytes_at(VARIANT, &8u16.to_le_bytes());
        let _ = m.write_bytes_at(VARIANT + 8, &(URL + 0x100).to_le_bytes());
        assert_eq!(call64(&mut m, "WebBrowser2_Navigate2", &[browser, VARIANT, 0, 0, 0, 0]), S_OK);
        assert_eq!(location(), "http://example.test/");
        assert_eq!(m.read_bytes(HIGH_OUT as u32, 40), Some(vec![0; 40]), "nothing at the low halves");
    }
}
