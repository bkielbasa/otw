//! The Windows Runtime classes Qt 6's Windows platform plug-in activates
//! to learn the system's colours (`Windows.UI.ViewManagement.UISettings`):
//! its C++/WinRT code throws (and nothing catches) when the class is not
//! registered, so a Qt 6 program ended before showing a window.
//!
//! `RoGetActivationFactory` gives the class's activation factory; its
//! `ActivateInstance` gives a UISettings object answering IUISettings,
//! IUISettings2 and IUISettings3 (`GetColorValue`: a light theme with
//! Windows' default blue accent). Other classes stay unregistered.
//! For 64-bit programs and 32-bit ones (#133): the objects' vtables and
//! interface pointers are the process's pointer size, and 32-bit callers'
//! methods are `stdcall`, each taking its own number of stack slots
//! (`arg_count32`).
//!
//! `Windows.Security.Credentials.KeyCredentialManager` (`keycred`) says
//! Windows Hello is not there, through an IAsyncOperation<bool>.
//!
//! `Windows.Storage.ApplicationData` and the other classes that describe
//! the running package (`package`) say that there is none.

mod keycred;
mod package;

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_INVALIDARG: u64 = 0x8007_0057;
const REGDB_E_CLASSNOTREG: u64 = 0x8004_0154;

/// The system's colours and settings.
pub const UI_SETTINGS: &str = "Windows.UI.ViewManagement.UISettings";

/// Windows Hello's key credentials (`keycred`): KeePassXC 2.8 asks
/// whether they are supported before it unlocks a database (#1916).
pub const KEY_CREDENTIAL_MANAGER: &str = keycred::CLASS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Factory,
    Settings,
    Settings2,
    Settings3,
    /// KeyCredentialManager's activation factory and statics.
    CredFactory,
    CredStatics,
    /// An IAsyncOperation<bool> already completed, and its IAsyncInfo.
    AsyncBool,
    AsyncInfo,
    /// The activation factories and statics of the package's classes.
    AppDataFactory,
    AppDataStatics,
    PackageFactory,
    PackageStatics,
    AppInfoFactory,
    AppInfoStatics,
}

const KINDS: [Kind; 14] = [
    Kind::Factory,
    Kind::Settings,
    Kind::Settings2,
    Kind::Settings3,
    Kind::CredFactory,
    Kind::CredStatics,
    Kind::AsyncBool,
    Kind::AsyncInfo,
    Kind::AppDataFactory,
    Kind::AppDataStatics,
    Kind::PackageFactory,
    Kind::PackageStatics,
    Kind::AppInfoFactory,
    Kind::AppInfoStatics,
];

/// Whether `class` is one of the classes served here.
pub fn is_class(class: &str) -> bool {
    class == UI_SETTINGS || class == KEY_CREDENTIAL_MANAGER || package::is_class(class)
}

const INSPECTABLE: [&str; 6] = ["QueryInterface", "AddRef", "Release", "GetIids", "GetRuntimeClassName", "GetTrustLevel"];

fn methods(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Factory => &["ActivateInstance"],
        Kind::Settings => &[
            "HandPreference",
            "CursorSize",
            "ScrollBarSize",
            "ScrollBarArrowSize",
            "ScrollBarThumbBoxSize",
            "MessageDuration",
            "AnimationsEnabled",
            "CaretBrowsingEnabled",
            "CaretBlinkRate",
            "CaretWidth",
            "DoubleClickTime",
            "MouseHoverTime",
            "UIElementColor",
        ],
        Kind::Settings2 => &["TextScaleFactor", "AddTextScaleFactorChanged", "RemoveTextScaleFactorChanged"],
        Kind::Settings3 => &["GetColorValue", "AddColorValuesChanged", "RemoveColorValuesChanged"],
        Kind::CredFactory | Kind::AppDataFactory | Kind::PackageFactory | Kind::AppInfoFactory => &["ActivateInstance"],
        Kind::AppDataStatics | Kind::PackageStatics | Kind::AppInfoStatics => package::STATICS,
        Kind::CredStatics => keycred::STATICS,
        Kind::AsyncBool => keycred::OPERATION,
        Kind::AsyncInfo => keycred::INFO,
    }
}

/// IIDs each interface answers to (besides IUnknown, IInspectable and
/// IAgileObject, which every object here answers to).
fn iid(kind: Kind) -> &'static str {
    match kind {
        Kind::Factory => "00000035-0000-0000-c000-000000000046",
        Kind::Settings => "85361600-1c63-4627-bcb1-3a89e0bc9c55",
        Kind::Settings2 => "bad82401-2721-44f9-bb91-2bb228be442f",
        Kind::Settings3 => "03021be4-5254-4781-8194-5168f7d06d7b",
        Kind::CredFactory | Kind::AppDataFactory | Kind::PackageFactory | Kind::AppInfoFactory => "00000035-0000-0000-c000-000000000046",
        Kind::AppDataStatics => package::APPLICATION_DATA_IID,
        Kind::PackageStatics => package::PACKAGE_IID,
        Kind::AppInfoStatics => package::APP_INFO_IID,
        Kind::CredStatics => keycred::STATICS_IID,
        Kind::AsyncBool => keycred::OPERATION_IID,
        Kind::AsyncInfo => keycred::INFO_IID,
    }
}

const IUNKNOWN: &str = "00000000-0000-0000-c000-000000000046";
const IINSPECTABLE: &str = "af86e2e0-b12d-4c6a-9c5a-d7aa65101e90";
const IAGILEOBJECT: &str = "94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90";

fn prefix(kind: Kind) -> String {
    format!("WR_{kind:?}_")
}

/// Every method's entry-point name, for the thunk table.
pub fn entry_names() -> Vec<String> {
    KINDS.iter().flat_map(|&kind| INSPECTABLE.iter().chain(methods(kind)).map(move |m| format!("{}{m}", prefix(kind)))).collect()
}

pub fn arg_count(name: &str) -> Option<usize> {
    name.starts_with("WR_").then_some(4)
}

/// The stack slots (4 bytes each, `this` first) a 32-bit caller passes to
/// a method (`WR_...`) or to one of the Windows Runtime's functions OTW
/// answers 32-bit programs for (`stdcall`: the callee pops them).
pub fn arg_count32(name: &str) -> Option<usize> {
    if let Some(rest) = name.strip_prefix("WR_") {
        let (_, method) = rest.split_once('_')?;
        if let Some(count) = keycred::arg_count32(method) {
            return Some(count);
        }
        return Some(match method {
            "AddRef" | "Release" => 1,
            "QueryInterface" | "GetIids" | "UIElementColor" | "GetColorValue" => 3,
            // (this, handler, &token); (this, token: an INT64 by value).
            "AddTextScaleFactorChanged" | "AddColorValuesChanged" | "RemoveTextScaleFactorChanged" | "RemoveColorValuesChanged" => 3,
            // (this, &value): GetRuntimeClassName, GetTrustLevel,
            // ActivateInstance and the properties.
            _ => 2,
        });
    }
    Some(match name {
        "RoInitialize" | "WindowsDeleteString" => 1,
        "WindowsGetStringRawBuffer" => 2,
        "RoGetActivationFactory" | "WindowsCreateString" => 3,
        "WindowsCreateStringReference" => 4,
        _ => return None,
    })
}

/// A GUID's bytes as stored, from its text.
pub fn guid_bytes(text: &str) -> [u8; 16] {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    let byte = |i: usize| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&[byte(3), byte(2), byte(1), byte(0)]);
    out[4..6].copy_from_slice(&[byte(5), byte(4)]);
    out[6..8].copy_from_slice(&[byte(7), byte(6)]);
    for (i, slot) in out.iter_mut().enumerate().skip(8) {
        *slot = byte(i);
    }
    out
}

/// The interface of a UISettings object an IID names (None: not one).
fn settings_interface(iid: &[u8]) -> Option<Kind> {
    if [IUNKNOWN, IINSPECTABLE, IAGILEOBJECT].iter().any(|g| iid == guid_bytes(g)) {
        return Some(Kind::Settings);
    }
    [Kind::Settings, Kind::Settings2, Kind::Settings3].into_iter().find(|&k| iid == guid_bytes(self::iid(k)))
}

/// The interface of the KeyCredentialManager factory an IID names.
fn cred_interface(iid: &[u8]) -> Option<Kind> {
    if [IUNKNOWN, IINSPECTABLE, IAGILEOBJECT, self::iid(Kind::CredFactory)].iter().any(|g| iid == guid_bytes(g)) {
        return Some(Kind::CredFactory);
    }
    (iid == guid_bytes(self::iid(Kind::CredStatics))).then_some(Kind::CredStatics)
}

/// The interface of an asynchronous operation an IID names.
fn operation_interface(iid: &[u8]) -> Option<Kind> {
    if [IUNKNOWN, IINSPECTABLE, IAGILEOBJECT, self::iid(Kind::AsyncBool)].iter().any(|g| iid == guid_bytes(g)) {
        return Some(Kind::AsyncBool);
    }
    (iid == guid_bytes(self::iid(Kind::AsyncInfo))).then_some(Kind::AsyncInfo)
}

/// A Windows.UI.Color (A, R, G, B) for a UIColorType: a light theme
/// (black on white) with Windows' default accent, #0078D7, lighter and
/// darker in steps.
pub fn color_value(kind: u32) -> [u8; 4] {
    let accent = |r: u8, g: u8, b: u8| [0xFF, r, g, b];
    match kind {
        0 => [0xFF, 0xFF, 0xFF, 0xFF],     // Background
        1 => [0xFF, 0x00, 0x00, 0x00],     // Foreground
        2 => accent(0x00, 0x26, 0x42),     // AccentDark3
        3 => accent(0x00, 0x3E, 0x92),     // AccentDark2
        4 => accent(0x00, 0x5A, 0x9E),     // AccentDark1
        5 => accent(0x00, 0x78, 0xD7),     // Accent
        6 => accent(0x42, 0x9C, 0xE3),     // AccentLight1
        7 => accent(0x76, 0xB9, 0xED),     // AccentLight2
        8 => accent(0xA6, 0xD8, 0xFF),     // AccentLight3
        _ => [0xFF, 0x00, 0x00, 0x00],     // Complement
    }
}

#[derive(Default, Debug)]
pub struct State {
    vtables: HashMap<Kind, u32>,
    /// Interface pointers handed out, each with its object (the first
    /// interface's pointer) and kind.
    objects: HashMap<u32, (u32, Kind)>,
    /// The interface pointers of each object, by kind.
    faces: HashMap<(u32, Kind), u32>,
    /// Event handlers registered (their tokens), never called: the
    /// colours do not change.
    next_token: u64,
    /// The asynchronous operations handed out, by object.
    operations: HashMap<u32, keycred::Operation>,
    /// The package's classes' factories, one object a class.
    factories: HashMap<Kind, u32>,
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&kind) {
        return table;
    }
    let names: Vec<String> = INSPECTABLE.iter().chain(methods(kind)).map(|m| format!("{}{m}", prefix(kind))).collect();
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, ctx.builtin_proc(name) as u64);
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtables.insert(kind, table);
    table
}

/// The pointer to `kind`'s interface of `object` (0: a new object).
fn interface(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, kind: Kind) -> u32 {
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().faces.get(&(object, kind)) {
        return va;
    }
    let table = vtable(ctx, memory, kind);
    let size = memory.ptr_size();
    let va = ctx.shared.borrow_mut().heap.alloc(2 * size).unwrap_or(0);
    let _ = memory.write_ptr(va, table as u64);
    let _ = memory.write_ptr(va + size, 0);
    let object = if object == 0 { va } else { object };
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().objects.insert(va, (object, kind));
    shared.ext.get_mut::<State>().faces.insert((object, kind), va);
    va
}

/// A pointer out at its whole address (a 64-bit program's may be above
/// 4 GiB, #2028); NULL skipped.
fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    if at != 0 {
        let _ = memory.write_ptr_at(at, value);
    }
}

/// RoGetActivationFactory(class, iid, &factory).
pub fn activation_factory(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: &str, iid: u32, out: u32) -> u64 {
    // (The IID and out are staged below 4 GiB, `registry::activation_factory`.)
    let out = u64::from(out);
    let wanted = memory.read_bytes(iid, 16).unwrap_or_default();
    if class == KEY_CREDENTIAL_MANAGER {
        let Some(kind) = cred_interface(&wanted) else {
            put_ptr(memory, out, 0);
            return E_NOINTERFACE;
        };
        let factory = interface(ctx, memory, 0, Kind::CredFactory);
        let va = interface(ctx, memory, factory, kind);
        put_ptr(memory, out, va as u64);
        return S_OK;
    }
    if package::is_class(class) {
        let va = package::factory(ctx, memory, class, &wanted);
        put_ptr(memory, out, u64::from(va.unwrap_or(0)));
        return if va.is_some() { S_OK } else { E_NOINTERFACE };
    }
    if class != UI_SETTINGS {
        put_ptr(memory, out, 0);
        return REGDB_E_CLASSNOTREG;
    }
    let known = [IUNKNOWN, IINSPECTABLE, IAGILEOBJECT, self::iid(Kind::Factory)].iter().any(|g| wanted == guid_bytes(g));
    if !known {
        put_ptr(memory, out, 0);
        return E_NOINTERFACE;
    }
    let factory = interface(ctx, memory, 0, Kind::Factory);
    put_ptr(memory, out, factory as u64);
    S_OK
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let count = if memory.ptr_size() == 8 { 4 } else { arg_count32(name)? };
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let rest = name.strip_prefix("WR_")?;
    let (_, method) = rest.split_once('_')?;
    let this = p(0);
    let Some((object, kind)) = ctx.shared.borrow().ext.get::<State>().objects.get(&this).copied() else {
        return ok(E_INVALIDARG);
    };
    if std::env::var_os("OTW_TRACE_COM").is_some() {
        eprintln!("[winrt] {kind:?}.{method}");
    }
    if let Some(value) = keycred::call(ctx, memory, object, kind, method, a) {
        return ok(value);
    }
    if let Some(value) = package::call(memory, kind, method, arg(1)) {
        return ok(value);
    }
    match method {
        "QueryInterface" => {
            let wanted = memory.read_bytes_at(arg(1), 16).unwrap_or_default();
            let found = match kind {
                Kind::Factory => [IUNKNOWN, IINSPECTABLE, IAGILEOBJECT, self::iid(Kind::Factory)].iter().any(|g| wanted == guid_bytes(g)).then_some(Kind::Factory),
                Kind::CredFactory | Kind::CredStatics => cred_interface(&wanted),
                Kind::AsyncBool | Kind::AsyncInfo => operation_interface(&wanted),
                Kind::Settings | Kind::Settings2 | Kind::Settings3 => settings_interface(&wanted),
                _ => package::query(kind, &wanted),
            };
            match found {
                Some(found) => {
                    let va = interface(ctx, memory, object, found);
                    put_ptr(memory, arg(2), va as u64);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, arg(2), 0);
                    ok(E_NOINTERFACE)
                }
            }
        }
        // Objects live as long as the process (there are few).
        "AddRef" | "Release" => ok(1),
        "GetIids" => {
            let _ = memory.write_u32_at(arg(1), 0);
            put_ptr(memory, arg(2), 0);
            ok(S_OK)
        }
        "GetRuntimeClassName" => {
            put_ptr(memory, arg(1), 0);
            ok(S_OK)
        }
        "GetTrustLevel" => {
            let _ = memory.write_u32_at(arg(1), 0); // BaseTrust
            ok(S_OK)
        }
        "ActivateInstance" => {
            let settings = interface(ctx, memory, 0, Kind::Settings);
            put_ptr(memory, arg(1), settings as u64);
            ok(S_OK)
        }
        "GetColorValue" => {
            // (this, UIColorType, &Color)
            let _ = memory.write_bytes_at(arg(2), &color_value(p(1)));
            ok(S_OK)
        }
        "UIElementColor" => {
            // (this, UIElementType, &Color): window text black, the rest
            // white but highlights.
            let color = match p(1) {
                0 | 2 | 8 | 10 => [0xFF, 0, 0, 0],
                4 | 5 => color_value(5),
                _ => [0xFF, 0xFF, 0xFF, 0xFF],
            };
            let _ = memory.write_bytes_at(arg(2), &color);
            ok(S_OK)
        }
        "TextScaleFactor" => {
            let _ = memory.write_u64_at(arg(1), 1.0f64.to_bits());
            ok(S_OK)
        }
        "AddTextScaleFactorChanged" | "AddColorValuesChanged" => {
            let token = {
                let mut shared = ctx.shared.borrow_mut();
                shared.ext.get_mut::<State>().next_token += 1;
                shared.ext.get_mut::<State>().next_token
            };
            let _ = memory.write_u64_at(arg(2), token);
            ok(S_OK)
        }
        "RemoveTextScaleFactorChanged" | "RemoveColorValuesChanged" => ok(S_OK),
        // (A WinRT boolean is one byte, and Windows writes that one:
        // fx2961.c, #2961.)
        "AnimationsEnabled" => {
            let _ = memory.write_bytes_at(arg(1), &[u8::from(crate::win32::access::animation())]);
            ok(S_OK)
        }
        "CaretBrowsingEnabled" => {
            let _ = memory.write_bytes_at(arg(1), &[0]);
            ok(S_OK)
        }
        "CaretBlinkRate" => {
            let _ = memory.write_u32_at(arg(1), 530);
            ok(S_OK)
        }
        "DoubleClickTime" => {
            let _ = memory.write_u32_at(arg(1), 500);
            ok(S_OK)
        }
        "MouseHoverTime" => {
            let _ = memory.write_u32_at(arg(1), 400);
            ok(S_OK)
        }
        "CaretWidth" => {
            let _ = memory.write_u32_at(arg(1), 1);
            ok(S_OK)
        }
        // The accessibility settings (#553), as SystemParametersInfo
        // answers them.
        "MessageDuration" => {
            let _ = memory.write_u32_at(arg(1), crate::win32::access::current().message_seconds);
            ok(S_OK)
        }
        // HandPreference_RightHanded (an enum: 32 bits).
        "HandPreference" => {
            let _ = memory.write_u32_at(arg(1), 1);
            ok(S_OK)
        }
        // Sizes (two floats).
        _ => {
            let _ = memory.write_u64_at(arg(1), 0);
            ok(S_OK)
        }
    }
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guids_are_stored_little_endian_in_their_first_three_parts() {
        assert_eq!(
            guid_bytes(IINSPECTABLE),
            [0xe0, 0xe2, 0x86, 0xaf, 0x2d, 0xb1, 0x6a, 0x4c, 0x9c, 0x5a, 0xd7, 0xaa, 0x65, 0x10, 0x1e, 0x90]
        );
    }

    #[test]
    fn uisettings_answers_for_its_interfaces_only() {
        assert_eq!(settings_interface(&guid_bytes(iid(Kind::Settings3))), Some(Kind::Settings3));
        assert_eq!(settings_interface(&guid_bytes(IINSPECTABLE)), Some(Kind::Settings));
        assert_eq!(settings_interface(&guid_bytes("00000000-0000-0000-0000-000000000001")), None);
    }

    #[test]
    fn a_32_bit_program_activates_uisettings_with_32_bit_objects() {
        // #133: DllGetActivationFactory and the objects' methods for a
        // 32-bit program: 4-byte vtable entries and interface pointers,
        // stdcall methods popping their own arguments.
        use crate::win32::nt6::testing::Sparse;
        use crate::win32::ImportName;
        let mut ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
        ctx.builtin = std::rc::Rc::new(procs);
        let mut memory = Sparse::new(4);
        // The class's name, an HSTRING made by WindowsCreateString.
        let units: Vec<u8> = UI_SETTINGS.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = memory.write_bytes(0x2000, &units);
        let made = crate::win32::nt::call(&ctx, &mut memory, "WindowsCreateString", &[0x2000, UI_SETTINGS.len() as u64, 0x3000]).unwrap();
        assert_eq!(made.wide, Some(0));
        let class = memory.read_u32(0x3000).unwrap();
        assert_eq!(memory.read_u32(0x3004), Some(0), "a 4-byte HSTRING");
        assert_eq!(crate::win32::nt::hstring_text(&mut memory, class), UI_SETTINGS);
        // The DLL's factory.
        let got = crate::win32::nt6::call(&ctx, &mut memory, "DllGetActivationFactory", &[class as u64, 0x4100]).unwrap();
        assert_eq!(got.wide, Some(S_OK));
        let factory = memory.read_u32(0x4100).unwrap();
        assert_ne!(factory, 0);
        assert_eq!(memory.read_u32(0x4104), Some(0), "a 4-byte pointer");
        let vtable = memory.read_u32(factory).unwrap();
        assert_eq!(memory.read_u32(vtable + 4 * 6), Some(ctx.builtin_proc("WR_Factory_ActivateInstance")));
        // ActivateInstance(this, &instance): two stack slots.
        let activated = call(&ctx, &mut memory, "WR_Factory_ActivateInstance", &[factory as u64, 0x4200]).unwrap();
        assert_eq!((activated.wide, activated.arg_count), (Some(S_OK), 2));
        let settings = memory.read_u32(0x4200).unwrap();
        assert_eq!(memory.read_u32(0x4204), Some(0));
        // QueryInterface(this, iid, &out) for IUISettings3, then
        // GetColorValue(this, Accent, &color).
        let _ = memory.write_bytes(0x5000, &guid_bytes(iid(Kind::Settings3)));
        let asked = call(&ctx, &mut memory, "WR_Settings_QueryInterface", &[settings as u64, 0x5000, 0x5100]).unwrap();
        assert_eq!((asked.wide, asked.arg_count), (Some(S_OK), 3));
        let settings3 = memory.read_u32(0x5100).unwrap();
        let color = call(&ctx, &mut memory, "WR_Settings3_GetColorValue", &[settings3 as u64, 5, 0x5200]).unwrap();
        assert_eq!(color.arg_count, 3);
        assert_eq!(memory.read_bytes(0x5200, 4).unwrap(), color_value(5));
        // AddRef(this); RemoveColorValuesChanged(this, INT64 token).
        assert_eq!(call(&ctx, &mut memory, "WR_Settings3_AddRef", &[settings3 as u64]).unwrap().arg_count, 1);
        assert_eq!(call(&ctx, &mut memory, "WR_Settings3_RemoveColorValuesChanged", &[settings3 as u64, 1, 0]).unwrap().arg_count, 3);
        // HandPreference: RightHanded, 32 bits.
        let _ = memory.write_u32(0x5304, 0xCCCC_CCCC);
        call(&ctx, &mut memory, "WR_Settings_HandPreference", &[settings as u64, 0x5300]).unwrap();
        assert_eq!((memory.read_u32(0x5300), memory.read_u32(0x5304)), (Some(1), Some(0xCCCC_CCCC)));
        // AnimationsEnabled: a boolean, one byte, on (#2961).
        let _ = memory.write_u32(0x5400, 0xCDCD_CDCD);
        call(&ctx, &mut memory, "WR_Settings_AnimationsEnabled", &[settings as u64, 0x5400]).unwrap();
        assert_eq!(memory.read_u32(0x5400), Some(0xCDCD_CD01));
        // The subsystem's stack slots for 32-bit callers.
        for (name, count) in [("WindowsCreateString", 3), ("WindowsCreateStringReference", 4), ("WindowsDeleteString", 1), ("RoGetActivationFactory", 3), ("RoInitialize", 1), ("DllGetActivationFactory", 2), ("WR_Factory_ActivateInstance", 2)] {
            assert_eq!(crate::win32::arg_count("combase.dll", &ImportName::ByName(name.into())), Some(count), "{name}");
        }
    }

    #[test]
    fn the_theme_is_light_with_a_blue_accent() {
        // Qt calls a theme dark when the foreground is lighter than black.
        assert_eq!(color_value(1), [0xFF, 0, 0, 0]);
        assert_eq!(color_value(0), [0xFF; 4]);
        assert_eq!(color_value(5), [0xFF, 0x00, 0x78, 0xD7]);
    }
}
