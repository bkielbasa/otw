//! What a program asks about the programs that open things (#2440, #2441):
//! `AssocQueryStringA/W` (SHLWAPI), `SHAssocEnumHandlers`,
//! `SHAssocEnumHandlersForProtocolByApplication`, `SHOpenWithDialog` and
//! `OpenAs_RunDLL` (SHELL32), with the `IEnumAssocHandlers` and
//! `IAssocHandler` objects the enumerations give.
//!
//! The answers are Windows' (measured, `assoc2440.c`,
//! testdata/assoc2440-windows.txt):
//!
//! - `AssocQueryString` takes an extension, a file's path (its extension)
//!   or a class's name, which a protocol is. A kind of file no class is
//!   there for is no failure: its command is `OpenWith.exe "%1"`, its
//!   program's name "Pick an app" and its own "EXT File"; with
//!   ASSOCF_INIT_IGNOREUNKNOWN it is ERROR_NO_ASSOCIATION. A name no class
//!   is there for is ERROR_NO_ASSOCIATION, and so is a verb the class does
//!   not have. A class whose program is gone still has its command; its
//!   executable is CO_E_APPNOTFOUND.
//! - The program's name is the `FriendlyAppName` of `Applications\x.exe`,
//!   else its file name without the extension (Windows reads the file's
//!   description first; the probe's programs had none).
//! - The W function fails on a buffer that is too small (the size needed
//!   is given), the A function cuts the text and succeeds.
//! - `SHAssocEnumHandlers` gives, as recommended, the kind's class's
//!   program, those of `OpenWithProgids` and `OpenWithList`, and those
//!   registered applications name for it; without the filter every
//!   `Applications\x.exe` besides.
//!
//! The picker itself is the shell's (`Request::OpenWith`); what the user
//! does there is not known to the caller, as on Windows, where it is
//! another process's window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{assoc, assoc_defaults, com::guid, explorer, unicode, userchoice, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_FAIL: u32 = 0x8000_4005;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const E_INVALIDARG: u32 = 0x8007_0057;
const NO_ASSOCIATION: u32 = assoc_defaults::NO_ASSOCIATION;
const FILE_NOT_FOUND: u32 = 0x8007_0002;
const INSUFFICIENT_BUFFER: u32 = 0x8007_007A;
const CANCELLED: u32 = 0x8007_04C7;
const CO_E_APPNOTFOUND: u32 = 0x8004_01F5;

pub const ASSOCSTR_COMMAND: u32 = 1;
pub const ASSOCSTR_EXECUTABLE: u32 = 2;
pub const ASSOCSTR_FRIENDLYDOCNAME: u32 = 3;
pub const ASSOCSTR_FRIENDLYAPPNAME: u32 = 4;
const ASSOCF_NOTRUNCATE: u32 = 0x20;
const ASSOCF_INIT_IGNOREUNKNOWN: u32 = 0x400;

const IID_ENUM: &str = "973810AE-9599-4B88-9E4D-6EE98C9552DA";
const IID_HANDLER: &str = "F04061AC-1659-4A3F-A954-775AA57FC083";
const IID_IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";

/// What the answers are looked up with.
pub struct Lookup<'a> {
    /// The user's registry root.
    pub hkcu: &'a str,
    /// The system folder, where `OpenWith.exe` is.
    pub system: &'a str,
    /// A program's full path when it is there (a bare name looked for).
    pub locate: &'a dyn Fn(&str) -> Option<String>,
}

/// What `AssocQueryString` is asked about: the class that opens it, and
/// the key that names it. None: a kind of file no class is there for.
fn subject(look: &Lookup, assoc: &str) -> Result<Option<(String, String)>, u32> {
    let is_path = assoc.contains(['\\', '/']) || assoc.as_bytes().get(1) == Some(&b':');
    if assoc.starts_with('.') || is_path {
        let ext = assoc::extension(assoc).ok_or(NO_ASSOCIATION)?;
        return Ok(assoc_defaults::class(&ext, look.hkcu).filter(|class| assoc::class_exists(look.hkcu, class)).map(|class| (class.clone(), class)));
    }
    if !assoc::class_exists(look.hkcu, assoc) {
        return Err(NO_ASSOCIATION);
    }
    let class = assoc_defaults::class(assoc, look.hkcu).unwrap_or_else(|| assoc.to_string());
    Ok(Some((class, assoc.to_string())))
}

/// The name a program goes by: `Applications\x.exe`'s FriendlyAppName,
/// else its file name without the extension.
pub fn friendly_app_name(hkcu: &str, program: &str) -> String {
    let file = program.rsplit(['\\', '/']).next().unwrap_or(program);
    assoc_defaults::class_text(hkcu, &format!("Applications\\{file}"), "FriendlyAppName").unwrap_or_else(|| file.rsplit_once('.').map_or(file, |(stem, _)| stem).to_string())
}

/// `AssocQueryString`'s text for `what` (ASSOCSTR_*) of `assoc` with
/// `verb`, or its HRESULT.
pub fn query_string(look: &Lookup, flags: u32, what: u32, assoc: &str, verb: Option<&str>) -> Result<String, u32> {
    if assoc.is_empty() {
        return Err(E_INVALIDARG);
    }
    if !(ASSOCSTR_COMMAND..=ASSOCSTR_FRIENDLYAPPNAME).contains(&what) {
        return Err(E_INVALIDARG);
    }
    let Some((class, named)) = subject(look, assoc)? else {
        // A kind of file nothing is registered for: Windows' picker.
        let opens = verb.is_none_or(|verb| verb.eq_ignore_ascii_case("open"));
        if flags & ASSOCF_INIT_IGNOREUNKNOWN != 0 || !opens {
            return Err(NO_ASSOCIATION);
        }
        let picker = format!("{}\\OpenWith.exe", look.system);
        let ext = assoc::extension(assoc).unwrap_or_default();
        return Ok(match what {
            ASSOCSTR_COMMAND => format!("{picker} \"%1\""),
            ASSOCSTR_EXECUTABLE => picker,
            ASSOCSTR_FRIENDLYDOCNAME => format!("{} File", ext.trim_start_matches('.').to_ascii_uppercase()),
            _ => "Pick an app".to_string(),
        });
    };
    let command = || match verb {
        None => assoc::command(&class, "open", look.hkcu),
        Some(verb) => assoc_defaults::class_text(look.hkcu, &format!("{class}\\shell\\{verb}\\command"), ""),
    }
    .ok_or(NO_ASSOCIATION);
    let executable = || (look.locate)(&assoc::split_command(&command()?).0).ok_or(CO_E_APPNOTFOUND);
    match what {
        ASSOCSTR_COMMAND => command(),
        ASSOCSTR_EXECUTABLE => executable(),
        ASSOCSTR_FRIENDLYDOCNAME => match assoc_defaults::class_text(look.hkcu, &named, "") {
            Some(name) => Ok(name),
            None if named == class && assoc::extension(assoc).is_some() => Ok(format!("{} File", assoc::extension(assoc).unwrap_or_default().trim_start_matches('.').to_ascii_uppercase())),
            None => Err(FILE_NOT_FOUND),
        },
        _ => executable().map(|program| friendly_app_name(look.hkcu, &program)).map_err(|_| NO_ASSOCIATION),
    }
}

/// How `text` goes to the caller's buffer of `room` characters (None: no
/// buffer): the HRESULT, the size given back, and what is written.
pub fn deliver(wide: bool, flags: u32, text: &str, room: Option<u32>) -> (u32, u32, Option<String>) {
    let length = if wide { text.encode_utf16().count() } else { unicode::string_to_ansi(text).len() } as u32;
    let needed = length + 1;
    let cut = |room: u32| {
        let keep = room.saturating_sub(1) as usize;
        if wide {
            String::from_utf16_lossy(&text.encode_utf16().take(keep).collect::<Vec<u16>>())
        } else {
            unicode::ansi_to_string(&unicode::string_to_ansi(text)[..keep.min(length as usize)])
        }
    };
    match room {
        // (The A function gives the size in bytes of the wide text.)
        None => (S_FALSE, if wide { needed } else { needed * 2 }, None),
        Some(room) if room >= needed => (S_OK, needed, Some(text.to_string())),
        Some(room) if !wide => (S_OK, room, (room > 0).then(|| cut(room))),
        Some(_) if flags & ASSOCF_NOTRUNCATE != 0 => (E_POINTER, needed, None),
        Some(room) => (INSUFFICIENT_BUFFER, needed, (room > 0).then(|| cut(room))),
    }
}

/// A program `SHAssocEnumHandlers` offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offered {
    /// Its path; None for a class whose program is gone (Windows lists it
    /// and has no name for it).
    pub name: Option<String>,
    pub ui_name: String,
    pub recommended: bool,
}

fn offer(look: &Lookup, out: &mut Vec<Offered>, program: &str, recommended: bool, keep_gone: bool) {
    let name = (look.locate)(program);
    if name.is_none() && !keep_gone {
        return;
    }
    let path = name.clone().unwrap_or_else(|| program.to_string());
    if out.iter().any(|have| have.name.as_deref().is_some_and(|have| have.eq_ignore_ascii_case(&path))) {
        return;
    }
    out.push(Offered { name, ui_name: friendly_app_name(look.hkcu, &path), recommended });
}

/// `SHAssocEnumHandlers` for `ext`: the programs registered for it (its
/// class's first), and with `all` the other programs that open files.
/// Nothing for what is no extension.
pub fn handlers(look: &Lookup, ext: &str, all: bool) -> Vec<Offered> {
    let mut out = Vec::new();
    if !ext.starts_with('.') || ext.len() < 2 {
        return out;
    }
    let ext = ext.to_ascii_lowercase();
    if let Some(command) = assoc_defaults::class(&ext, look.hkcu).and_then(|class| assoc::command(&class, "open", look.hkcu)) {
        offer(look, &mut out, &assoc::split_command(&command).0, true, true);
    }
    for handler in assoc::handlers(&ext, look.hkcu) {
        offer(look, &mut out, &handler.program(), true, false);
    }
    for app in userchoice::registered_for(look.hkcu, &ext) {
        offer(look, &mut out, &assoc::split_command(&app.command).0, true, false);
    }
    if all {
        for handler in assoc::applications(look.hkcu).into_iter().chain(assoc::installed_programs(look.hkcu)) {
            offer(look, &mut out, &handler.program(), false, false);
        }
    }
    out
}

/// `SHAssocEnumHandlersForProtocolByApplication` for `scheme`: the
/// programs registered applications name for it, else its own class's;
/// ERROR_NO_ASSOCIATION for a protocol with no key of its own.
pub fn protocol_handlers(look: &Lookup, scheme: &str) -> Result<Vec<Offered>, u32> {
    if scheme.is_empty() || !assoc::class_exists(look.hkcu, scheme) {
        return Err(NO_ASSOCIATION);
    }
    let mut out = Vec::new();
    for app in userchoice::registered_for(look.hkcu, scheme) {
        offer(look, &mut out, &assoc::split_command(&app.command).0, true, false);
    }
    if out.is_empty() {
        if let Some(command) = assoc::command(scheme, "open", look.hkcu) {
            offer(look, &mut out, &assoc::split_command(&command).0, true, false);
        }
    }
    Ok(out)
}

// ── The calls ────────────────────────────────────────────────────────────

/// The COM methods in vtable order, with their argument counts (`this`
/// first).
const METHODS: [(&str, usize); 14] = [
    ("AssocEnum_QueryInterface", 3),
    ("AssocEnum_AddRef", 1),
    ("AssocEnum_Release", 1),
    ("AssocEnum_Next", 4),
    ("AssocHandler_QueryInterface", 3),
    ("AssocHandler_AddRef", 1),
    ("AssocHandler_Release", 1),
    ("AssocHandler_GetName", 2),
    ("AssocHandler_GetUIName", 2),
    ("AssocHandler_GetIconLocation", 3),
    ("AssocHandler_IsRecommended", 1),
    ("AssocHandler_MakeDefault", 2),
    ("AssocHandler_Invoke", 2),
    ("AssocHandler_CreateInvoker", 3),
];

/// The objects' entry points (OLE32's thunks).
pub fn methods() -> impl Iterator<Item = &'static str> {
    METHODS.iter().map(|(name, _)| *name)
}

/// The argument count of one of the functions or methods served here, by
/// the DLL (lower case) it is asked of.
pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    match (dll, name) {
        ("shlwapi.dll", "AssocQueryStringA" | "AssocQueryStringW") => Some(6),
        ("shell32.dll", "SHAssocEnumHandlers" | "SHAssocEnumHandlersForProtocolByApplication") => Some(3),
        ("shell32.dll", "SHOpenWithDialog") => Some(2),
        ("shell32.dll", "OpenAs_RunDLL" | "OpenAs_RunDLLA" | "OpenAs_RunDLLW") => Some(4),
        ("ole32.dll", _) => METHODS.iter().find(|(method, _)| *method == name).map(|(_, count)| *count),
        _ => None,
    }
}

/// Where a program named by a class's command is, for the caller: a full
/// path that is a file, a bare name as `ShellExecute` finds it.
fn locate(ctx: &ApiContext, hkcu: &str, program: &str) -> Option<String> {
    let before = ctx.shared.borrow().last_error;
    let paths = crate::win32::crt::Paths::of(ctx);
    let is_file = |path: &str| {
        let found = |path: &[u8]| paths.resolve(path, crate::win32::security::FileOp::Read).is_ok_and(|host| host.is_file());
        found(path.as_bytes()) || crate::win32::crt::system32_in_system(&paths.absolute(path.as_bytes())).is_some_and(|system| found(&system))
    };
    let found = if program.contains(['\\', '/', ':']) {
        is_file(program).then(|| program.to_string())
    } else {
        let current = String::from_utf8_lossy(&ctx.shared.borrow().current_dir).into_owned();
        let path = crate::win32::env::get(ctx, "PATH").unwrap_or_default();
        let dirs = assoc::search_order(&current, &[crate::win32::system_directory(ctx), "C:\\WINDOWS\\SYSTEM"], &path);
        assoc::find_program(program, &dirs, Some(hkcu), &is_file).map(|found| found.program)
    };
    // (Looking is no failure of the caller's.)
    ctx.shared.borrow_mut().last_error = before;
    found
}

/// The object's fields after its vtable and reference count: two numbers,
/// then pointers of eight bytes each.
fn field(memory: &mut dyn GuestMemory, object: u32, index: u32) -> u32 {
    2 * memory.ptr_size() + object + index * 4
}

fn pointer(memory: &mut dyn GuestMemory, object: u32, index: u32) -> u32 {
    2 * memory.ptr_size() + object + 8 + index * 8
}

fn refs(memory: &mut dyn GuestMemory, object: u32) -> u32 {
    let size = memory.ptr_size();
    memory.read_u32(object + size).unwrap_or(0)
}

fn set_refs(memory: &mut dyn GuestMemory, object: u32, count: u32) {
    let size = memory.ptr_size();
    let _ = memory.write_u32(object + size, count);
}

/// A string the caller frees with CoTaskMemFree.
fn task_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let Some(address) = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2) else { return 0 };
    unicode::write_wide(memory, address, &units, true);
    address
}

/// A copy of the wide string at `kept` for the caller to free.
fn copy_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, kept: u32) -> u32 {
    let text = String::from_utf16_lossy(&unicode::read_wstr(memory, kept));
    task_string(ctx, memory, &text)
}

/// An object with `pointers` pointer fields: its address (0: no memory).
fn object(ctx: &ApiContext, memory: &mut dyn GuestMemory, prefix: &str, pointers: u32) -> u32 {
    let size = 2 * memory.ptr_size() + 8 + pointers * 8;
    let Some(address) = ctx.shared.borrow_mut().heap.alloc(size) else { return 0 };
    let _ = memory.write_bytes(address, &vec![0; size as usize]);
    let names: Vec<&str> = methods().filter(|name| name.starts_with(prefix)).collect();
    crate::win32::set_vtable(ctx, memory, address, &names);
    set_refs(memory, address, 1);
    address
}

/// An enumerator of `offered`: its address.
fn enumerator(ctx: &ApiContext, memory: &mut dyn GuestMemory, offered: &[Offered]) -> u32 {
    let all = object(ctx, memory, "AssocEnum_", offered.len() as u32);
    if all == 0 {
        return 0;
    }
    let count_at = field(memory, all, 1);
    let _ = memory.write_u32(count_at, offered.len() as u32);
    for (index, one) in offered.iter().enumerate() {
        let handler = object(ctx, memory, "AssocHandler_", 2);
        if handler == 0 {
            continue;
        }
        let recommended_at = field(memory, handler, 0);
        let _ = memory.write_u32(recommended_at, u32::from(one.recommended));
        let name = one.name.as_deref().map_or(0, |name| task_string(ctx, memory, name));
        let ui = task_string(ctx, memory, &one.ui_name);
        for (slot, text) in [(0, name), (1, ui)] {
            let at = pointer(memory, handler, slot);
            let _ = memory.write_bytes(at, &u64::from(text).to_le_bytes());
        }
        let at = pointer(memory, all, index as u32);
        let _ = memory.write_bytes(at, &u64::from(handler).to_le_bytes());
    }
    all
}

fn read_pointer(memory: &mut dyn GuestMemory, object: u32, index: u32) -> u32 {
    let at = pointer(memory, object, index);
    memory.read_u32(at).unwrap_or(0)
}

/// The text of a program's string argument: wide, or in the code page.
fn text_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    Some(if wide {
        String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))
    } else {
        let bytes = crate::win32::read_cstr_at(memory, va);
        String::from_utf8_lossy(&crate::win32::crt::path_in(ctx, memory, bytes)).into_owned()
    })
}

/// The shell is asked which program opens `file` (a path or a link);
/// `exec`: and to open it with the one chosen.
fn ask_open_with(file: &str, exec: bool) -> bool {
    let file = file.trim().trim_matches('"');
    !file.is_empty() && explorer::ask(explorer::Request::OpenWith { file: file.to_string(), exec })
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(dll, name)?;
    if args.len() < count {
        return None;
    }
    use crate::win32::nt6::typeinfo::write_ptr;
    let w = crate::win32::x64::whole_args(ctx, &args[..count]);
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let find = |program: &str| locate(ctx, &hkcu, program);
    let look = Lookup { hkcu: &hkcu, system: crate::win32::system_directory(ctx), locate: &find };
    let this = args[0];
    let value = match name {
        // (flags, what, association, verb, out, &size)
        "AssocQueryStringA" | "AssocQueryStringW" => {
            let wide = name.ends_with('W');
            let assoc = text_at(ctx, memory, w[2], wide);
            let verb = text_at(ctx, memory, w[3], wide);
            let (Some(assoc), true) = (assoc, w[5] != 0) else { return Some(ApiOutcome::new(E_INVALIDARG, count)) };
            match query_string(&look, args[0], args[1], &assoc, verb.as_deref()) {
                Err(failure) => failure,
                Ok(text) => {
                    let room = memory.read_bytes_at(w[5], 4).map_or(0, |bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
                    let (result, size, written) = deliver(wide, args[0], &text, (w[4] != 0).then_some(room));
                    if let Some(written) = written {
                        if wide {
                            unicode::write_wide_at(memory, w[4], &written.encode_utf16().collect::<Vec<u16>>(), true);
                        } else {
                            let mut bytes = unicode::string_to_ansi(&written);
                            bytes.push(0);
                            let _ = memory.write_bytes_at(w[4], &bytes);
                        }
                    }
                    let _ = memory.write_bytes_at(w[5], &size.to_le_bytes());
                    result
                }
            }
        }
        // (extension, filter, &enumerator)
        "SHAssocEnumHandlers" => {
            if w[2] == 0 {
                return Some(ApiOutcome::new(E_INVALIDARG, count));
            }
            let ext = text_at(ctx, memory, w[0], true).unwrap_or_default();
            let offered = handlers(&look, &ext, args[1] == 0);
            let all = enumerator(ctx, memory, &offered);
            write_ptr(memory, w[2], u64::from(all));
            if all == 0 { E_OUTOFMEMORY } else { S_OK }
        }
        // (protocol, iid, &enumerator)
        "SHAssocEnumHandlersForProtocolByApplication" => {
            if w[2] == 0 {
                return Some(ApiOutcome::new(E_INVALIDARG, count));
            }
            let scheme = text_at(ctx, memory, w[0], true).unwrap_or_default();
            let iid = memory.read_bytes_at(w[1], 16).unwrap_or_default();
            match protocol_handlers(&look, &scheme) {
                Ok(_) if iid != guid(IID_ENUM) && iid != guid(IID_IUNKNOWN) => {
                    write_ptr(memory, w[2], 0);
                    E_NOINTERFACE
                }
                Ok(offered) => {
                    let all = enumerator(ctx, memory, &offered);
                    write_ptr(memory, w[2], u64::from(all));
                    if all == 0 { E_OUTOFMEMORY } else { S_OK }
                }
                Err(failure) => {
                    write_ptr(memory, w[2], 0);
                    failure
                }
            }
        }
        // (owner, OPENASINFO: file, class, flags): OAIF_EXEC opens it too.
        "SHOpenWithDialog" => {
            let size = u64::from(memory.ptr_size());
            let file = if w[1] == 0 { 0 } else { crate::win32::nt6::typeinfo::read_ptr(memory, w[1]) };
            let flags = memory.read_bytes_at(w[1] + 2 * size, 4).map_or(0, |bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
            match text_at(ctx, memory, file, true) {
                None => E_INVALIDARG,
                // (What the user does there is not known here: without a
                // shell nobody chose.)
                Some(file) if ask_open_with(&file, flags & 4 != 0) => S_OK,
                Some(_) => CANCELLED,
            }
        }
        // rundll32 shell32.dll,OpenAs_RunDLL FILE: (owner, instance, the
        // command line, show).
        "OpenAs_RunDLL" | "OpenAs_RunDLLA" | "OpenAs_RunDLLW" => {
            if let Some(file) = text_at(ctx, memory, w[2], name.ends_with('W')) {
                ask_open_with(&file, true);
            }
            0
        }
        "AssocEnum_QueryInterface" | "AssocHandler_QueryInterface" => {
            let iid = memory.read_bytes_at(w[1], 16).unwrap_or_default();
            let own = if name.starts_with("AssocEnum_") { IID_ENUM } else { IID_HANDLER };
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
        "AssocEnum_AddRef" | "AssocHandler_AddRef" => {
            let count = refs(memory, this) + 1;
            set_refs(memory, this, count);
            count
        }
        "AssocHandler_Release" => {
            let count = refs(memory, this).saturating_sub(1);
            set_refs(memory, this, count);
            if count == 0 {
                for slot in 0..2 {
                    let text = read_pointer(memory, this, slot);
                    if text != 0 {
                        ctx.shared.borrow_mut().heap.free(text);
                    }
                }
                ctx.shared.borrow_mut().heap.free(this);
            }
            count
        }
        // (The handlers it holds go with it, but for those handed out.)
        "AssocEnum_Release" => {
            let count = refs(memory, this).saturating_sub(1);
            set_refs(memory, this, count);
            if count == 0 {
                let (next_at, count_at) = (field(memory, this, 0), field(memory, this, 1));
                let (next, held) = (memory.read_u32(next_at).unwrap_or(0), memory.read_u32(count_at).unwrap_or(0));
                for index in next..held {
                    let handler = read_pointer(memory, this, index);
                    if handler != 0 {
                        dispatch(ctx, memory, "ole32.dll", "AssocHandler_Release", &[handler]);
                    }
                }
                ctx.shared.borrow_mut().heap.free(this);
            }
            count
        }
        // (count, handlers out, &fetched)
        "AssocEnum_Next" => {
            if w[2] == 0 {
                return Some(ApiOutcome::new(E_POINTER, count));
            }
            let (next_at, count_at) = (field(memory, this, 0), field(memory, this, 1));
            let (mut next, held) = (memory.read_u32(next_at).unwrap_or(0), memory.read_u32(count_at).unwrap_or(0));
            let size = u64::from(memory.ptr_size());
            let mut fetched = 0u32;
            while fetched < args[1] && next < held {
                let handler = read_pointer(memory, this, next);
                write_ptr(memory, w[2] + u64::from(fetched) * size, u64::from(handler));
                next += 1;
                fetched += 1;
            }
            let _ = memory.write_u32(next_at, next);
            if w[3] != 0 {
                let _ = memory.write_bytes_at(w[3], &fetched.to_le_bytes());
            }
            if fetched == args[1] { S_OK } else { S_FALSE }
        }
        "AssocHandler_GetName" | "AssocHandler_GetUIName" => {
            if w[1] == 0 {
                return Some(ApiOutcome::new(E_POINTER, count));
            }
            let kept = read_pointer(memory, this, u32::from(name.ends_with("GetUIName")));
            let text = if kept == 0 { 0 } else { copy_string(ctx, memory, kept) };
            write_ptr(memory, w[1], u64::from(text));
            if text == 0 { E_FAIL } else { S_OK }
        }
        // (&path, &index): the program's own first icon.
        "AssocHandler_GetIconLocation" => {
            let kept = read_pointer(memory, this, 0);
            let text = if kept == 0 || w[1] == 0 { 0 } else { copy_string(ctx, memory, kept) };
            if w[1] != 0 {
                write_ptr(memory, w[1], u64::from(text));
            }
            if w[2] != 0 {
                let _ = memory.write_bytes_at(w[2], &0u32.to_le_bytes());
            }
            if text == 0 { E_FAIL } else { S_OK }
        }
        "AssocHandler_IsRecommended" => {
            let at = field(memory, this, 0);
            if memory.read_u32(at).unwrap_or(0) != 0 { S_OK } else { S_FALSE }
        }
        // (Not measured: a program does not make the choice, the user
        // does, in Default apps.)
        "AssocHandler_MakeDefault" | "AssocHandler_Invoke" | "AssocHandler_CreateInvoker" => E_NOTIMPL,
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// The probe's registry and kept lines, for the tests here and
/// `appassoc`'s.
#[cfg(test)]
#[path = "assoc2440_fixture.rs"]
pub(crate) mod fixture;

#[cfg(test)]
#[path = "assocapi_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "assoc2440_execute_tests.rs"]
mod execute_tests;
