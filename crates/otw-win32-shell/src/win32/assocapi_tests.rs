//! `assocapi` against what Windows printed (testdata/assoc2440-windows.txt)
//! and through its calls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::assoc2440_fixture as fixture;
use crate::win32::{nt6::testing::Sparse, registry};

fn drive(tag: &str) -> std::path::PathBuf {
    let root = crate::win32::crt::TestDir::drive(&format!("assocapi-{tag}")).kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    root
}

fn located(program: &str) -> Option<String> {
    fixture::is_there(program).then(|| program.to_string())
}

fn what_of(name: &str) -> u32 {
    ["COMMAND", "EXECUTABLE", "FRIENDLYDOCNAME", "FRIENDLYAPPNAME"].iter().position(|n| *n == name).unwrap() as u32 + 1
}

/// Every `query` line: the HRESULT, the size and the text of the A and the
/// W function, for extensions, classes, protocols and a path, registered
/// or not, with verbs, flags and buffers of every size.
#[test]
fn assoc_query_string_answers_as_windows_measured_in_both_widths() {
    let root = drive("query");
    let hkcu = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
    fixture::register(hkcu);
    let look = Lookup { hkcu, system: fixture::SYSTEM, locate: &located };
    let mut replayed = 0;
    for line in fixture::LINES.lines().filter(|line| line.starts_with("query ") && line.contains(" verb ")) {
        let parts: Vec<&str> = line.split(" | ").collect();
        let assoc = fixture::quoted(parts[0])[0].clone();
        let after = parts[0].rsplit_once("\" verb ").unwrap().1;
        let words: Vec<&str> = after.split(' ').collect();
        let (verb, flags, room) = (words[0], u32::from_str_radix(words[2], 16).unwrap(), words[4].parse::<i32>().unwrap());
        let what = what_of(parts[0].split(' ').nth(1).unwrap());
        let verb = (verb != "(null)").then_some(verb);
        for (wide, part) in [(false, parts[1]), (true, parts[2])] {
            let given = if room < 0 { 600 } else { room as u32 };
            let (result, size, text) = match query_string(&look, flags, what, &assoc, verb) {
                Err(failure) => (failure, given, None),
                Ok(text) => deliver(wide, flags, &text, (room != 0).then_some(given)),
            };
            let got = format!("{} {result:08x} {size} \"{}\"", if wide { "W" } else { "A" }, text.unwrap_or_default());
            assert_eq!(got, part.replace("<W>", fixture::WORK), "{line}");
        }
        replayed += 1;
    }
    assert_eq!(replayed, 87);
    // No size, no association, an empty one: invalid arguments.
    assert_eq!(query_string(&look, 0, ASSOCSTR_EXECUTABLE, "", None), Err(E_INVALIDARG));
    assert!(fixture::LINES.contains("query empty assoc | A 80070057 40"));
    let _ = std::fs::remove_dir_all(root);
}

/// Every `handlers` and `protocol handlers` line: how many are offered,
/// which, by what names, and whether recommended.
#[test]
fn the_handlers_enumerated_are_those_windows_measured() {
    let root = drive("handlers");
    let hkcu = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
    fixture::register(hkcu);
    let look = Lookup { hkcu, system: fixture::SYSTEM, locate: &located };
    let shown = |offered: &[Offered], recommended: bool| {
        let own: Vec<String> = offered
            .iter()
            .filter_map(|one| {
                let name = one.name.clone()?.replace(fixture::WORK, "<W>");
                Some(if recommended { format!("[{name}|{}|{}]", one.ui_name, if one.recommended { "recommended" } else { "not recommended" }) } else { format!("[{name}|{}]", one.ui_name) })
            })
            .collect();
        if own.is_empty() { "none".to_string() } else { own.join(" ") }
    };
    let mut replayed = 0;
    for line in fixture::LINES.lines() {
        let parts: Vec<&str> = line.split(" | ").collect();
        if line.starts_with("handlers ") {
            let ext = line.split('"').nth(1).unwrap();
            let all = parts[0].ends_with(" all");
            let offered = handlers(&look, ext, all);
            let count = if all { format!("at least one {}", if offered.is_empty() { "no" } else { "yes" }) } else { format!("count {}", offered.len()) };
            assert_eq!(format!("00000000 {count}"), parts[1], "{line}");
            assert_eq!(format!("own {}", shown(&offered, true)), parts[2], "{line}");
        } else if line.starts_with("protocol handlers ") {
            let scheme = line.split('"').nth(1).unwrap();
            let (result, offered) = match protocol_handlers(&look, scheme) {
                Ok(offered) => (0, offered),
                Err(failure) => (failure, Vec::new()),
            };
            assert_eq!(format!("{result:08x} count {}", offered.len()), parts[1], "{line}");
            assert_eq!(shown(&offered, false), parts[2], "{line}");
        } else {
            continue;
        }
        replayed += 1;
    }
    assert_eq!(replayed, 15);
    let _ = std::fs::remove_dir_all(root);
}

fn put_wide(memory: &mut Sparse, at: u32, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide(memory, at, &units, true);
}

fn wide_at(memory: &mut Sparse, at: u32) -> String {
    String::from_utf16_lossy(&unicode::read_wstr(memory, at))
}

/// A program on drive C: that opens `.otwdoc` files, and a context.
fn viewer(root: &std::path::Path) -> ApiContext {
    std::fs::create_dir_all(root.join("APP")).unwrap();
    std::fs::write(root.join("APP").join("viewer.exe"), b"MZ").unwrap();
    let ctx = ApiContext::default();
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    registry::set_string(&format!("{hkcu}\\Software\\Classes\\.otwdoc"), "", b"otwdocfile");
    registry::set_string(&format!("{hkcu}\\Software\\Classes\\otwdocfile"), "", b"OTW Document");
    registry::set_string(&format!("{hkcu}\\Software\\Classes\\otwdocfile\\shell\\open\\command"), "", b"\"C:\\APP\\viewer.exe\" \"%1\"");
    ctx
}

/// The calls themselves: the texts read and written in the caller's width,
/// the size given back, the program found on the drive.
#[test]
fn the_calls_read_and_write_the_callers_strings_in_both_widths() {
    let root = drive("calls");
    let ctx = viewer(&root);
    let mut memory = Sparse::new(4);
    let call = |memory: &mut Sparse, dll: &str, name: &str, args: &[u32]| dispatch(&ctx, memory, dll, name, args).unwrap().value;
    // W: (flags, ASSOCSTR_EXECUTABLE, ".otwdoc", NULL, out, &size)
    put_wide(&mut memory, 0x200, ".otwdoc");
    memory.write_u32(0x300, 260).unwrap();
    assert_eq!(call(&mut memory, "shlwapi.dll", "AssocQueryStringW", &[0, 2, 0x200, 0, 0x400, 0x300]), S_OK);
    assert_eq!((wide_at(&mut memory, 0x400).as_str(), memory.read_u32(0x300)), ("C:\\APP\\viewer.exe", Some(18)));
    // A, the document's name.
    memory.write_bytes(0x200, b".otwdoc\0").unwrap();
    memory.write_u32(0x300, 260).unwrap();
    assert_eq!(call(&mut memory, "shlwapi.dll", "AssocQueryStringA", &[0, 3, 0x200, 0, 0x400, 0x300]), S_OK);
    assert_eq!((memory.read_bytes(0x400, 13).unwrap().as_slice(), memory.read_u32(0x300)), (&b"OTW Document\0"[..], Some(13)));
    // No buffer: the size. No size: invalid.
    put_wide(&mut memory, 0x200, ".otwdoc");
    assert_eq!(call(&mut memory, "shlwapi.dll", "AssocQueryStringW", &[0, 2, 0x200, 0, 0, 0x300]), S_FALSE);
    assert_eq!(memory.read_u32(0x300), Some(18));
    assert_eq!(call(&mut memory, "shlwapi.dll", "AssocQueryStringW", &[0, 2, 0x200, 0, 0x400, 0]), E_INVALIDARG);
    assert_eq!(call(&mut memory, "shlwapi.dll", "AssocQueryStringW", &[0, 2, 0, 0, 0x400, 0x300]), E_INVALIDARG);
    // The functions are found by their DLLs' names.
    assert_eq!(arg_count("shlwapi.dll", "AssocQueryStringA"), Some(6));
    assert_eq!(arg_count("shell32.dll", "SHOpenWithDialog"), Some(2));
    assert_eq!(arg_count("kernel32.dll", "AssocQueryStringA"), None);
    let _ = std::fs::remove_dir_all(root);
}

/// SHAssocEnumHandlers' objects: Next hands the handlers out one by one,
/// each with its path, its name and whether it is recommended.
#[test]
fn the_enumerator_hands_out_handlers_with_their_names() {
    let root = drive("enum");
    let ctx = viewer(&root);
    let mut memory = Sparse::new(4);
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, if name.starts_with("SH") { "shell32.dll" } else { "ole32.dll" }, name, args).unwrap().value;
    put_wide(&mut memory, 0x200, ".otwdoc");
    // (extension, ASSOC_FILTER_RECOMMENDED, &enumerator)
    assert_eq!(call(&mut memory, "SHAssocEnumHandlers", &[0x200, 1, 0x100]), S_OK);
    let all = memory.read_u32(0x100).unwrap();
    assert_eq!(call(&mut memory, "AssocEnum_Next", &[all, 1, 0x110, 0x114]), S_OK);
    let handler = memory.read_u32(0x110).unwrap();
    assert_eq!(memory.read_u32(0x114), Some(1));
    assert_eq!(call(&mut memory, "AssocHandler_GetName", &[handler, 0x120]), S_OK);
    let name = memory.read_u32(0x120).unwrap();
    assert_eq!(wide_at(&mut memory, name), "C:\\APP\\viewer.exe");
    assert_eq!(call(&mut memory, "AssocHandler_GetUIName", &[handler, 0x120]), S_OK);
    let name = memory.read_u32(0x120).unwrap();
    assert_eq!(wide_at(&mut memory, name), "viewer");
    assert_eq!(call(&mut memory, "AssocHandler_IsRecommended", &[handler]), S_OK);
    assert_eq!(call(&mut memory, "AssocHandler_Release", &[handler]), 0);
    // No more.
    assert_eq!(call(&mut memory, "AssocEnum_Next", &[all, 1, 0x110, 0x114]), S_FALSE);
    assert_eq!(memory.read_u32(0x114), Some(0));
    assert_eq!(call(&mut memory, "AssocEnum_Release", &[all]), 0);
    // A protocol nobody registered: no enumerator.
    put_wide(&mut memory, 0x200, "otwnolink");
    memory.write_bytes(0x240, &guid(IID_ENUM)).unwrap();
    assert_eq!(call(&mut memory, "SHAssocEnumHandlersForProtocolByApplication", &[0x200, 0x240, 0x100]), NO_ASSOCIATION);
    assert_eq!(memory.read_u32(0x100), Some(0));
    let _ = std::fs::remove_dir_all(root);
}

/// `SHOpenWithDialog` and `rundll32 shell32.dll,OpenAs_RunDLL FILE` ask
/// the shell for its picker; without a shell nobody chooses.
#[test]
fn the_picker_is_asked_of_the_shell() {
    use crate::win32::explorer::{self, Request};
    let root = drive("picker");
    let ctx = viewer(&root);
    let mut memory = Sparse::new(4);
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, "shell32.dll", name, args).unwrap().value;
    // OPENASINFO { file, class, flags }
    put_wide(&mut memory, 0x200, "C:\\My Documents\\a.otwnone");
    for (at, value) in [(0x300, 0x200), (0x304, 0), (0x308, 4)] {
        memory.write_u32(at, value).unwrap();
    }
    assert_eq!(call(&mut memory, "SHOpenWithDialog", &[0, 0x300]), CANCELLED, "no shell");
    crate::win32::prompt::attach_host();
    assert_eq!(call(&mut memory, "SHOpenWithDialog", &[0, 0x300]), S_OK);
    assert_eq!(explorer::take_next(), Some(Request::OpenWith { file: "C:\\My Documents\\a.otwnone".into(), exec: true }));
    // Without OAIF_EXEC the program is only chosen.
    memory.write_u32(0x308, 1).unwrap();
    assert_eq!(call(&mut memory, "SHOpenWithDialog", &[0, 0x300]), S_OK);
    assert_eq!(explorer::take_next(), Some(Request::OpenWith { file: "C:\\My Documents\\a.otwnone".into(), exec: false }));
    // (owner, instance, the command line, show)
    memory.write_bytes(0x200, b"\"C:\\My Documents\\b.otwnone\"\0").unwrap();
    call(&mut memory, "OpenAs_RunDLL", &[0, 0, 0x200, 1]);
    assert_eq!(explorer::take_next(), Some(Request::OpenWith { file: "C:\\My Documents\\b.otwnone".into(), exec: true }));
    put_wide(&mut memory, 0x200, "mailto:ann@example.com");
    call(&mut memory, "OpenAs_RunDLLW", &[0, 0, 0x200, 1]);
    assert_eq!(explorer::take_next(), Some(Request::OpenWith { file: "mailto:ann@example.com".into(), exec: true }));
    let _ = std::fs::remove_dir_all(root);
}
