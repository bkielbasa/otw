//! The running object table between the test's processes (#1794), each
//! an `apartment_world::World` with a process ID of its own, against what
//! Windows does (com1622.c round `rot`, the `rot` lines of
//! `testdata/com1793-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::apartment_world::{iid, World, OUT, OUT2};

const WINDOWS: &str = include_str!("testdata/com1793-windows.txt");

fn windows(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"))
}

/// A process of the test: its own ID, its thread 1 a single-threaded
/// apartment with a channel window.
fn process() -> World {
    let mut w = World::new(8);
    let pid = kobj::with(|k| k.new_pid(0, false));
    w.ctx.shared.borrow_mut().pid = pid;
    w.with_channel_window();
    w.apartment(1, true);
    w
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn file(w: &mut World, path: &str) -> u64 {
    let ctx = w.ctx.clone();
    moniker::new(&ctx, w, Kind::File { path: units(path), saved: None })
}

fn item(w: &mut World, text: &str) -> u64 {
    let ctx = w.ctx.clone();
    moniker::new(&ctx, w, Kind::Item { delim: Some(units("!")), item: Some(units(text)) })
}

fn class(w: &mut World, n: u8) -> u64 {
    let ctx = w.ctx.clone();
    moniker::new(&ctx, w, Kind::Class([n; 16]))
}

fn composite(w: &mut World, parts: Vec<u64>) -> u64 {
    let ctx = w.ctx.clone();
    moniker::new(&ctx, w, Kind::Composite(parts))
}

fn reg(w: &mut World, flags: u64, object: u64, moniker_at: u64) -> (u64, u32) {
    let ctx = w.ctx.clone();
    register(&ctx, w, flags, object, moniker_at)
}

fn running(w: &mut World, moniker_at: u64) -> u64 {
    let ctx = w.ctx.clone();
    is_running(&ctx, w, moniker_at)
}

fn unreg(w: &mut World, cookie: u32) -> u64 {
    let ctx = w.ctx.clone();
    revoke(&ctx, w, cookie)
}

fn get(w: &mut World, moniker_at: u64) -> Option<(u64, u64)> {
    let ctx = w.ctx.clone();
    get_object(&ctx, w, moniker_at)
}

/// GetObject in `client` of an object `server` registered: asked, carried
/// out there, asked again.
fn get_across(client: &mut World, server: &mut World, moniker_at: u64) -> (u64, u64) {
    if let Some(got) = get(client, moniker_at) {
        return got;
    }
    server.pump(1);
    get(client, moniker_at).expect("answered")
}

#[test]
fn register_holds_one_reference_of_an_object_and_says_when_its_moniker_was_there() {
    assert!(windows("rot table=").contains("refs=+1 again=000401e7 refs=+1 distinct=1 anyclient=80004015 cookie=0"));
    assert!(windows("rot table=").contains("null=80070057"));
    assert!(windows("rot revoke ").ends_with("refs=+0"));
    let mut w = process();
    let object = w.object();
    let refs = w.refs(object);
    let one = file(&mut w, "C:\\Docs\\Report1794.txt");
    let (hr, first) = reg(&mut w, 0, object, one);
    assert_eq!((hr, first != 0), (S_OK, true));
    let other = file(&mut w, "c:\\docs\\REPORT1794.TXT");
    let (hr, second) = reg(&mut w, ROTFLAGS_REGISTRATIONKEEPSALIVE, object, other);
    assert_eq!((hr, second != first), (MK_S_MONIKERALREADYREGISTERED, true));
    assert_eq!(w.refs(object), refs + 1, "one reference however often");
    assert_eq!(reg(&mut w, ROTFLAGS_ALLOWANYCLIENT, object, one), (CO_E_WRONG_SERVER_IDENTITY, 0));
    assert_eq!(reg(&mut w, 0, 0, one).0, E_INVALIDARG);
    assert_eq!(unreg(&mut w, first), S_OK);
    assert_eq!(w.refs(object), refs + 1);
    assert_eq!(running(&mut w, one), S_OK, "the other registration stays");
    assert_eq!(unreg(&mut w, second), S_OK);
    assert_eq!(w.refs(object), refs, "let go with its last registration");
    assert_eq!(running(&mut w, one), S_FALSE);
}

#[test]
fn revoke_and_note_change_time_take_only_the_processs_own_cookies() {
    assert!(windows("rot table=").contains("note-bad=80070057 revoke-bad=80070057"));
    assert!(windows("rot revoke ").contains("again=80070057"));
    assert!(windows("rot child enum=").contains("revoke-parents=80070057"));
    let mut a = process();
    let mut b = process();
    let object = a.object();
    let mk = item(&mut a, "Sheet1794");
    let (_, cookie) = reg(&mut a, 0, object, mk);
    let ctx = b.ctx.clone();
    assert_eq!(note_change_time(&ctx, cookie, 5), E_INVALIDARG);
    assert_eq!(unreg(&mut b, cookie), E_INVALIDARG);
    assert_eq!(unreg(&mut a, 0x7FFF_1794), E_INVALIDARG);
    assert_eq!(unreg(&mut a, cookie), S_OK);
    assert_eq!(unreg(&mut a, cookie), E_INVALIDARG);
    let ctx = a.ctx.clone();
    assert_eq!(note_change_time(&ctx, cookie, 5), E_INVALIDARG);
}

#[test]
fn the_time_of_last_change_is_the_one_noted_found_whatever_the_paths_case() {
    assert!(windows("rot table=").contains("note=00000000 time=00000000 same=1"));
    let mut w = process();
    let object = w.object();
    let mk = file(&mut w, "C:\\Docs\\Time1794.txt");
    let (_, cookie) = reg(&mut w, 0, object, mk);
    let ctx = w.ctx.clone();
    w.memory.write_bytes(OUT2 as u32, &0x01DB_1794_0000_0001u64.to_le_bytes()).unwrap();
    assert_eq!(method(&ctx, &mut w, "Rot_NoteChangeTime", &[0, u64::from(cookie), OUT2]), Some(S_OK));
    let upper = file(&mut w, "C:\\DOCS\\TIME1794.TXT");
    assert_eq!(method(&ctx, &mut w, "Rot_GetTimeOfLastChange", &[0, upper, OUT]), Some(S_OK));
    assert_eq!(w.get(OUT), 0x01DB_1794_0000_0001);
    let none = file(&mut w, "C:\\Docs\\None1794.txt");
    assert_eq!(time_of_last_change(&ctx, &mut w, none).0, MK_E_UNAVAILABLE);
}

#[test]
fn get_object_gives_the_object_itself_in_its_process_and_a_proxy_in_another() {
    assert!(windows("rot self enum=").contains("get=00000000 same=1"));
    assert!(windows("rot child table=").contains("get=00000000 call=parent"));
    let mut a = process();
    let mut b = process();
    let object = a.object();
    let mk = file(&mut a, "C:\\Docs\\Shared1794.txt");
    reg(&mut a, 0, object, mk);
    assert_eq!(get(&mut a, mk), Some((S_OK, object)));
    // In another process, its own moniker of the same file.
    let theirs = file(&mut b, "c:\\docs\\shared1794.txt");
    assert_eq!(running(&mut b, theirs), S_OK);
    let (hr, got) = get_across(&mut b, &mut a, theirs);
    assert_eq!(hr, S_OK);
    let remote = super::super::proxy::get(&b.ctx, got).and_then(|p| p.remote).map(|r| r.pid);
    assert_eq!(remote, Some(a.ctx.shared.borrow().pid));
    let missing = item(&mut b, "Missing1794");
    assert_eq!(get(&mut b, missing), Some((MK_E_UNAVAILABLE, 0)));
}

#[test]
fn each_moniker_kind_is_found_by_its_comparison_data_across_processes() {
    assert!(windows("rot child table=").contains("running-file=00000000 running-upper=00000000 running-item=00000000 running-comp=00000000 running-class=00000000"));
    let mut a = process();
    let mut b = process();
    let object = a.object();
    let made = [
        (file(&mut a, "C:\\Docs\\K1794.txt"), file(&mut b, "C:\\DOCS\\k1794.TXT"), file(&mut b, "C:\\Docs\\K1795.txt")),
        (item(&mut a, "Range1794"), item(&mut b, "RANGE1794"), item(&mut b, "Range1795")),
        (class(&mut a, 0x94), class(&mut b, 0x94), class(&mut b, 0x95)),
    ];
    for &(theirs, same, other) in &made {
        reg(&mut a, 0, object, theirs);
        assert_eq!((running(&mut b, same), running(&mut b, other)), (S_OK, S_FALSE));
    }
    let parts = vec![file(&mut a, "C:\\Docs\\Book1794.xls"), item(&mut a, "Sheet1")];
    let theirs = composite(&mut a, parts);
    reg(&mut a, 0, object, theirs);
    let parts = vec![file(&mut b, "c:\\docs\\book1794.xls"), item(&mut b, "SHEET1")];
    let same = composite(&mut b, parts);
    let parts = vec![file(&mut b, "c:\\docs\\book1794.xls"), item(&mut b, "Sheet2")];
    let other = composite(&mut b, parts);
    assert_eq!((running(&mut b, same), running(&mut b, other)), (S_OK, S_FALSE));
}

#[test]
fn a_processs_entries_end_with_it() {
    assert!(windows("rot death ").contains("running=00000001 get=800401e3") && windows("rot death ").contains("gone-after=at-once"));
    let mut a = process();
    let mut b = process();
    let object = a.object();
    let mk = item(&mut a, "Gone1794");
    reg(&mut a, 0, object, mk);
    let theirs = item(&mut b, "Gone1794");
    assert_eq!(running(&mut b, theirs), S_OK);
    kobj::end(a.ctx.shared.borrow().pid, 0);
    assert_eq!(running(&mut b, theirs), S_FALSE);
    assert_eq!(get(&mut b, theirs), Some((MK_E_UNAVAILABLE, 0)));
}

#[test]
fn enum_running_gives_every_processs_monikers_in_the_order_registered() {
    // (Display name and IsSystemMoniker kind of each, as registered.)
    let line = windows("rot child enum=");
    for entry in ["!Sheet1:4;", "DD01::7;", "C:\\Rot1794\\Doc.txt!Sheet1:1;", "C:\\Rot1794\\Doc.txt:2;", "c:\\rot1794\\DOC.TXT:2;"] {
        assert!(line.contains(entry), "{entry}");
    }
    let mut a = process();
    let mut b = process();
    let object = a.object();
    let first = file(&mut a, "C:\\Docs\\EnumOrder1794.txt");
    reg(&mut a, 0, object, first);
    let second = item(&mut b, "EnumOrder1794");
    let theirs = b.object();
    reg(&mut b, 0, theirs, second);
    let parts = vec![file(&mut a, "C:\\Docs\\EnumOrder1794.xls"), class(&mut a, 7)];
    let third = composite(&mut a, parts);
    reg(&mut a, 0, object, third);
    let ctx = b.ctx.clone();
    let seen = monikers(&ctx, &mut b);
    // (Other tests' processes have entries in the session's table too.)
    let ours = |m: u64| match moniker::kind_of(&ctx, m) {
        Some(Kind::File { path, .. }) => path == units("C:\\Docs\\EnumOrder1794.txt"),
        Some(Kind::Item { item, .. }) => item == Some(units("EnumOrder1794")),
        Some(Kind::Composite(parts)) => matches!(moniker::kind_of(&ctx, parts[0]), Some(Kind::File { path, .. }) if path == units("C:\\Docs\\EnumOrder1794.xls")),
        _ => false,
    };
    let mine: Vec<u64> = seen.iter().copied().filter(|&m| ours(m)).collect();
    assert_eq!(mine.len(), 3);
    assert!(matches!(moniker::kind_of(&ctx, mine[0]), Some(Kind::File { .. })), "registered first");
    assert_eq!(mine[1], second, "its own moniker itself");
    let Some(Kind::Composite(parts)) = moniker::kind_of(&ctx, mine[2]) else { panic!("third") };
    assert!(matches!(moniker::kind_of(&ctx, parts[1]), Some(Kind::Class(c)) if c == [7; 16]));
    assert_eq!(method(&ctx, &mut b, "Rot_EnumRunning", &[0, OUT]), Some(S_OK));
    assert_ne!(b.get(OUT), 0);
}

#[test]
fn an_active_object_is_the_item_moniker_bang_clsid() {
    assert!(windows("rot table=").contains("active=00000000 refs=+1 get-active=00000000 same=1"));
    assert!(windows("rot self enum=").contains("!{17941794-1794-1794-1794-17941794DD02}:4;"));
    assert!(windows("rot revoke ").contains("revoke-active=00000000 get-active=800401e3"));
    let mut w = process();
    let object = w.object();
    let ctx = w.ctx.clone();
    w.memory.write_bytes(0xC00, &[0x17; 16]).unwrap();
    assert_eq!(register_active(&ctx, &mut w, object, 0xC00, 0, OUT2), S_OK);
    let cookie = w.memory.read_u32(OUT2 as u32).unwrap();
    let bang = item(&mut w, &crate::win32::shell::guid_text(&[0x17; 16]));
    assert_eq!(running(&mut w, bang), S_OK);
    assert_eq!(get_active(&ctx, &mut w, 0xC00, OUT), Some(S_OK));
    assert_eq!(w.get(OUT), object);
    assert_eq!(revoke_active(&ctx, &mut w, cookie), S_OK);
    assert_eq!(get_active(&ctx, &mut w, 0xC00, OUT), Some(MK_E_UNAVAILABLE));
    assert_eq!(w.get(OUT), 0);
}

#[test]
fn a_file_monikers_bind_finds_the_running_object_first() {
    assert!(windows("rot child enum=").contains("bind=00000000 call=parent mk-running=00000000"));
    let mut a = process();
    let mut b = process();
    let object = a.object();
    let mk = file(&mut a, "C:\\Nowhere1794\\Bound.txt");
    reg(&mut a, 0, object, mk);
    let ctx = a.ctx.clone();
    assert_eq!(bind_running(&ctx, &mut a, mk, iid("persist"), OUT), Some(Some(S_OK)));
    assert_eq!(a.get(OUT), object);
    let theirs = file(&mut b, "C:\\Nowhere1794\\Bound.txt");
    let ctx = b.ctx.clone();
    assert_eq!(bind_running(&ctx, &mut b, theirs, iid("persist"), OUT), Some(None), "waiting for the server");
    let missing = file(&mut b, "C:\\Nowhere1794\\Other.txt");
    assert_eq!(bind_running(&ctx, &mut b, missing, iid("persist"), OUT), None);
}
