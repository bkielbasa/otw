//! `IApplicationAssociationRegistration` (`CLSID_ApplicationAssociationRegistration`,
//! served by SHELL32 through OLE32): which class opens an extension or a
//! protocol for the user, and whether it is an application's. Firefox asks
//! it whether it is the default browser at every start (`http`'s class,
//! then that class's command against its own path) and, after making
//! itself the default, whether the choice took.
//!
//! `IApplicationAssociationRegistrationUI` (`LaunchAdvancedAssociationUI`)
//! is Windows' "Set Program Associations" page for one application. Firefox
//! opens it when it could not make itself the default with one click (its
//! classes not registered yet: a copy of Firefox that was never installed
//! registers them in the user's classes through its helper only then). The
//! user asked to make the program the default, so OTW makes its registered
//! associations the user's choices at once, signed, rather than showing a
//! page to tick them on.
//!
//! The answers are `userchoice`'s. An object holds only its vtable and
//! its reference count.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{com::guid, unicode, userchoice, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
/// HRESULT_FROM_WIN32(ERROR_NO_ASSOCIATION).
pub const NO_ASSOCIATION: u32 = 0x8007_0483;

pub const CLSID: &str = "591209C7-767B-42B2-9FBA-44EE4615F2C7";
const IID: &str = "4E530B0A-E611-4C77-A3AC-9031D022281B";
pub const CLSID_UI: &str = "1968106D-F3B5-44CF-890E-116FCB9ECEF1";
const IID_UI: &str = "1F76A169-F994-40AC-8FC8-0959E8874710";
const IID_IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";

/// The methods in vtable order, with their argument counts (`this` first).
const METHODS: [(&str, usize); 13] = [
    ("AppAssoc_QueryInterface", 3),
    ("AppAssoc_AddRef", 1),
    ("AppAssoc_Release", 1),
    ("AppAssoc_QueryCurrentDefault", 5),
    ("AppAssoc_QueryAppIsDefault", 6),
    ("AppAssoc_QueryAppIsDefaultAll", 4),
    ("AppAssoc_SetAppAsDefault", 4),
    ("AppAssoc_SetAppAsDefaultAll", 2),
    ("AppAssoc_ClearUserAssociations", 1),
    ("AppAssocUI_QueryInterface", 3),
    ("AppAssocUI_AddRef", 1),
    ("AppAssocUI_Release", 1),
    ("AppAssocUI_LaunchAdvancedAssociationUI", 2),
];

/// An interface's method-name prefix and IID.
fn interface(ui: bool) -> (&'static str, &'static str) {
    if ui {
        ("AppAssocUI_", IID_UI)
    } else {
        ("AppAssoc_", IID)
    }
}

/// The vtable's entry points (OLE32's thunks).
pub fn methods() -> impl Iterator<Item = &'static str> {
    METHODS.iter().map(|(name, _)| *name)
}

pub fn arg_count(name: &str) -> Option<usize> {
    METHODS.iter().find(|(m, _)| *m == name).map(|(_, n)| *n)
}

/// Whether `clsid` is a class served here.
pub fn is_class(clsid: &[u8]) -> bool {
    clsid == guid(CLSID) || clsid == guid(CLSID_UI)
}

fn refs(memory: &mut dyn GuestMemory, object: u32) -> u32 {
    let size = memory.ptr_size();
    memory.read_u32(object + size).unwrap_or(0)
}

fn set_refs(memory: &mut dyn GuestMemory, object: u32, count: u32) {
    let size = memory.ptr_size();
    let _ = memory.write_u32(object + size, count);
}

/// `CoCreateInstance` of class `clsid`: the interface `iid` asks for.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], iid: &[u8], out: u32) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let (prefix, own) = interface(clsid == guid(CLSID_UI));
    if iid != guid(own) && iid != guid(IID_IUNKNOWN) {
        let _ = memory.write_ptr(out, 0);
        return E_NOINTERFACE;
    }
    let size = memory.ptr_size();
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(2 * size) else {
        let _ = memory.write_ptr(out, 0);
        return E_OUTOFMEMORY;
    };
    let names: Vec<&str> = methods().filter(|name| name.starts_with(prefix)).collect();
    crate::win32::set_vtable(ctx, memory, object, &names);
    set_refs(memory, object, 1);
    let _ = memory.write_ptr(out, u64::from(object));
    S_OK
}

/// The program's string at its whole address (a 64-bit program's may be
/// above 4 GiB, #1667).
fn wide(memory: &mut dyn GuestMemory, va: u64) -> String {
    match u32::try_from(va) {
        Ok(0) => String::new(),
        Ok(low) => String::from_utf16_lossy(&unicode::read_wstr(memory, low)),
        Err(_) => crate::win32::nt6::typeinfo::wide_at(memory, va),
    }
}

/// A string the caller frees with CoTaskMemFree.
fn task_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let Some(address) = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2) else { return 0 };
    unicode::write_wide(memory, address, &units, true);
    address
}

/// What a query of `query` is: an extension, or a protocol.
fn kind_of(query: &str) -> u32 {
    if query.starts_with('.') {
        userchoice::AT_FILEEXTENSION
    } else {
        userchoice::AT_URLPROTOCOL
    }
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let this = args[0];
    // The program's strings, IIDs and out pointers whole (#1667).
    use crate::win32::nt6::typeinfo::write_ptr;
    let w = crate::win32::x64::whole_args(ctx, &args[..count]);
    let put32 = |memory: &mut dyn GuestMemory, va: u64, value: u32| {
        let _ = memory.write_bytes_at(va, &value.to_le_bytes());
    };
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let value = match name {
        "AppAssoc_QueryInterface" | "AppAssocUI_QueryInterface" => {
            let iid = memory.read_bytes_at(w[1], 16).unwrap_or_default();
            let (_, own) = interface(name.starts_with("AppAssocUI_"));
            if w[2] == 0 {
                E_POINTER
            } else if iid == guid(own) || iid == guid(IID_IUNKNOWN) {
                let count = refs(memory, this) + 1;
                set_refs(memory, this, count);
                write_ptr(memory, w[2], u64::from(this));
                S_OK
            } else {
                write_ptr(memory, w[2], 0);
                E_NOINTERFACE
            }
        }
        "AppAssoc_AddRef" | "AppAssocUI_AddRef" => {
            let count = refs(memory, this) + 1;
            set_refs(memory, this, count);
            count
        }
        "AppAssoc_Release" | "AppAssocUI_Release" => {
            let count = refs(memory, this).saturating_sub(1);
            set_refs(memory, this, count);
            if count == 0 {
                ctx.shared.borrow_mut().heap.free(this);
            }
            count
        }
        // (query, type, level, &class)
        "AppAssoc_QueryCurrentDefault" => {
            if w[4] == 0 {
                return Some(ApiOutcome::new(E_POINTER, count));
            }
            let query = wide(memory, w[1]);
            match userchoice::current_default(&hkcu, &query, args[2], args[3]) {
                Some(class) => {
                    let text = task_string(ctx, memory, &class);
                    write_ptr(memory, w[4], u64::from(text));
                    if text == 0 {
                        E_OUTOFMEMORY
                    } else {
                        S_OK
                    }
                }
                None => {
                    write_ptr(memory, w[4], 0);
                    NO_ASSOCIATION
                }
            }
        }
        // (query, type, level, application, &is default)
        "AppAssoc_QueryAppIsDefault" => {
            let (query, app) = (wide(memory, w[1]), wide(memory, w[4]));
            let current = userchoice::current_default(&hkcu, &query, args[2], args[3]);
            let class = userchoice::app_class(&hkcu, &app, &query);
            let yes = matches!((current, class), (Some(a), Some(b)) if a.eq_ignore_ascii_case(&b));
            if w[5] != 0 {
                put32(memory, w[5], u32::from(yes));
            }
            S_OK
        }
        // (level, application, &is default): for all it registered.
        "AppAssoc_QueryAppIsDefaultAll" => {
            let app = wide(memory, w[2]);
            let caps = userchoice::capabilities(&hkcu, &app);
            let yes = !caps.is_empty()
                && caps.iter().all(|(query, class)| {
                    userchoice::current_default(&hkcu, query, kind_of(query), args[1]).is_some_and(|c| c.eq_ignore_ascii_case(class))
                });
            if w[3] != 0 {
                put32(memory, w[3], u32::from(yes));
            }
            S_OK
        }
        // (application, extension or protocol, type): the user's choice.
        "AppAssoc_SetAppAsDefault" => {
            let (app, query) = (wide(memory, w[1]), wide(memory, w[2]));
            match userchoice::app_class(&hkcu, &app, &query) {
                Some(class) => {
                    let query = if query.starts_with('.') { query.to_ascii_lowercase() } else { query };
                    userchoice::choose(&hkcu, &query, &class);
                    S_OK
                }
                None => NO_ASSOCIATION,
            }
        }
        // SetAppAsDefaultAll(application), and the "Set Program
        // Associations" page for it: every association it registered.
        "AppAssoc_SetAppAsDefaultAll" | "AppAssocUI_LaunchAdvancedAssociationUI" => {
            let app = wide(memory, w[1]);
            let caps = userchoice::capabilities(&hkcu, &app);
            for (query, class) in &caps {
                let query = if query.starts_with('.') { query.to_ascii_lowercase() } else { query.clone() };
                userchoice::choose(&hkcu, &query, class);
            }
            if caps.is_empty() {
                NO_ASSOCIATION
            } else {
                S_OK
            }
        }
        // The user's choices go back to the classes registered: not
        // offered (Windows 8 on does not either).
        "AppAssoc_ClearUserAssociations" => 0x8000_4001, // E_NOTIMPL
        _ => return None,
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
    use crate::win32::{nt6::testing::Sparse, registry};

    fn drive(tag: &str) -> std::path::PathBuf {
        let root = crate::win32::crt::TestDir::drive(&format!("appassoc-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        root
    }

    fn put_wide(memory: &mut Sparse, at: u32, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        unicode::write_wide(memory, at, &units, true);
    }

    #[test]
    fn firefox_finds_itself_the_default_browser_once_it_chose_itself() {
        let root = drive("firefox");
        let ctx = ApiContext::default();
        let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        // CoCreateInstance(CLSID_ApplicationAssociationRegistration, ...,
        // IID_IApplicationAssociationRegistration, &object)
        assert!(is_class(&guid(CLSID)));
        assert_eq!(create(&ctx, &mut memory, &guid(CLSID), &guid(IID), 0x100), S_OK);
        let object = memory.read_u32(0x100).unwrap();
        // Before: no browser at all.
        put_wide(&mut memory, 0x200, "http");
        assert_eq!(call(&mut memory, "AppAssoc_QueryCurrentDefault", &[object, 0x200, 1, 1, 0x108]), NO_ASSOCIATION);
        // Firefox's class and its choice of it, as Firefox writes them.
        registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\FirefoxURL-1\\shell\\open\\command", "", b"\"C:\\ff\\firefox.exe\" -osint -url \"%1\"");
        userchoice::choose(&hkcu, "http", "FirefoxURL-1");
        assert_eq!(call(&mut memory, "AppAssoc_QueryCurrentDefault", &[object, 0x200, 1, 1, 0x108]), S_OK);
        let text = memory.read_u32(0x108).unwrap();
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, text)), "FirefoxURL-1");
        // Its capabilities say the same.
        let caps = "Software\\Clients\\StartMenuInternet\\Firefox-1\\Capabilities";
        registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", "Firefox-1", caps.as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), "http", b"FirefoxURL-1");
        put_wide(&mut memory, 0x300, "Firefox-1");
        assert_eq!(call(&mut memory, "AppAssoc_QueryAppIsDefault", &[object, 0x200, 1, 1, 0x300, 0x10C]), S_OK);
        assert_eq!(memory.read_u32(0x10C), Some(1));
        assert_eq!(call(&mut memory, "AppAssoc_QueryAppIsDefaultAll", &[object, 1, 0x300, 0x10C]), S_OK);
        assert_eq!(memory.read_u32(0x10C), Some(1));
        // Another interface: none.
        let _ = memory.write_bytes(0x400, &guid("00000001-0000-0000-C000-000000000046"));
        assert_eq!(call(&mut memory, "AppAssoc_QueryInterface", &[object, 0x400, 0x110]), E_NOINTERFACE);
        assert_eq!(call(&mut memory, "AppAssoc_Release", &[object]), 0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn set_app_as_default_makes_a_signed_choice() {
        let root = drive("set");
        let ctx = ApiContext::default();
        let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
        let mut memory = Sparse::new(4);
        let caps = "Software\\Clients\\StartMenuInternet\\Browser\\Capabilities";
        registry::set_string(&format!("{hkcu}\\Software\\RegisteredApplications"), "Browser", caps.as_bytes());
        registry::set_string(&format!("{hkcu}\\{caps}\\FileAssociations"), ".HTM", b"BrowserHTML");
        registry::set_string(&format!("{hkcu}\\Software\\Classes\\BrowserHTML\\shell\\open\\command"), "", b"browser.exe %1");
        assert_eq!(create(&ctx, &mut memory, &guid(CLSID), &guid(IID), 0x100), S_OK);
        let object = memory.read_u32(0x100).unwrap();
        put_wide(&mut memory, 0x300, "Browser");
        assert_eq!(dispatch(&ctx, &mut memory, "AppAssoc_SetAppAsDefaultAll", &[object, 0x300]).unwrap().value, S_OK);
        assert_eq!(userchoice::chosen(&hkcu, ".htm").as_deref(), Some("BrowserHTML"));
        assert!(userchoice::signed(&hkcu, ".htm"));
        put_wide(&mut memory, 0x300, "Nobody");
        assert_eq!(dispatch(&ctx, &mut memory, "AppAssoc_SetAppAsDefaultAll", &[object, 0x300]).unwrap().value, NO_ASSOCIATION);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_program_associations_page_makes_the_programs_choices() {
        // Firefox's fallback when it could not set itself with one click:
        // its helper registered its classes and capabilities in the
        // user's keys, then LaunchAdvancedAssociationUI("Firefox-1").
        let root = drive("ui");
        let ctx = ApiContext::default();
        let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
        let mut memory = Sparse::new(4);
        let caps = "Software\\Clients\\StartMenuInternet\\Firefox-1\\Capabilities";
        registry::set_string(&format!("{hkcu}\\Software\\RegisteredApplications"), "Firefox-1", caps.as_bytes());
        registry::set_string(&format!("{hkcu}\\{caps}\\URLAssociations"), "https", b"FirefoxURL-1");
        registry::set_string(&format!("{hkcu}\\{caps}\\FileAssociations"), ".html", b"FirefoxHTML-1");
        assert!(is_class(&guid(CLSID_UI)));
        // Not the registration interface: only its own.
        assert_eq!(create(&ctx, &mut memory, &guid(CLSID_UI), &guid(IID), 0x100), E_NOINTERFACE);
        assert_eq!(create(&ctx, &mut memory, &guid(CLSID_UI), &guid(IID_UI), 0x100), S_OK);
        let object = memory.read_u32(0x100).unwrap();
        put_wide(&mut memory, 0x300, "Firefox-1");
        assert_eq!(dispatch(&ctx, &mut memory, "AppAssocUI_LaunchAdvancedAssociationUI", &[object, 0x300]).unwrap().value, S_OK);
        assert_eq!(userchoice::chosen(&hkcu, "https").as_deref(), Some("FirefoxURL-1"));
        assert_eq!(userchoice::chosen(&hkcu, ".html").as_deref(), Some("FirefoxHTML-1"));
        assert!(userchoice::signed(&hkcu, "https") && userchoice::signed(&hkcu, ".html"));
        assert_eq!(dispatch(&ctx, &mut memory, "AppAssocUI_Release", &[object]).unwrap().value, 0);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A 64-bit program's IID, strings and out pointers on its heap above
    /// 4 GiB (#1667): read and written at their whole addresses.
    #[test]
    fn a_64_bit_programs_strings_and_outs_above_4_gib_are_used_whole() {
        use crate::win32::nt6::testing::High;
        use crate::win32::nt6::typeinfo::read_ptr;
        const IID_AT: u64 = 0x2_0000_1000;
        const QUERY: u64 = 0x2_0000_2000;
        const OUT: u64 = 0x2_0000_3000;
        let root = drive("high");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        assert_eq!(create(&ctx, &mut m, &guid(CLSID), &guid(IID), 0x100), S_OK);
        let object = read_ptr(&mut m, 0x100);
        let call = |m: &mut High, name: &str, wide: &[u64]| {
            let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
            crate::win32::x64::with_whole(&ctx, wide, || dispatch(&ctx, m, name, &narrow)).unwrap().value
        };
        let _ = m.write_bytes_at(IID_AT, &guid(IID_IUNKNOWN));
        assert_eq!(call(&mut m, "AppAssoc_QueryInterface", &[object, IID_AT, OUT]), S_OK);
        assert_eq!(read_ptr(&mut m, OUT), object);
        // (query, AT_FILEEXTENSION, AL_EFFECTIVE, &class): none for it.
        let _ = m.write_bytes_at(QUERY, &".otwnone\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
        let _ = m.write_bytes_at(OUT + 8, &[0xAA; 8]);
        assert_eq!(call(&mut m, "AppAssoc_QueryCurrentDefault", &[object, QUERY, 0, 1, OUT + 8]), NO_ASSOCIATION);
        assert_eq!(m.read_bytes_at(OUT + 8, 8), Some(vec![0; 8]), "cleared at the whole address");
        let _ = m.write_bytes_at(OUT + 16, &[0xAA; 4]);
        assert_eq!(call(&mut m, "AppAssoc_QueryAppIsDefault", &[object, QUERY, 0, 1, QUERY, OUT + 16]), S_OK);
        assert_eq!(m.read_bytes_at(OUT + 16, 4), Some(vec![0; 4]), "not the default, written whole");
        assert_eq!(m.read_bytes(OUT as u32, 24), Some(vec![0; 24]), "nothing at the low halves");
        let _ = std::fs::remove_dir_all(root);
    }
}
