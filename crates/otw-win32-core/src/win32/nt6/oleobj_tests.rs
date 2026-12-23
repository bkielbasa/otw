//! `oleobj` against what Windows answered (`ole1624.c`'s `obj_round` and
//! round 2, run 51345924140, Server 2025 64-bit; 32-bit and Server 2022
//! alike): each object's calls logged as the probe logs them, its objects
//! (`ole_world`'s) above 4 GiB for a 64-bit program. The probe's objects
//! are numbered in the order they were made; the lines are compared with
//! them numbered from the first one each names.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::ole_world::{iid_of, Fake, World, CLSID_P1, CLSID_P2, CLSID_P3, CLSID_PX};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/ole1624-windows.txt");
const UNTOUCHED: u64 = 0xAAAA;

fn windows(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("no Windows line {prefix:?}"))
}

/// `line` with its objects numbered 1, 2, ... in the order it names them.
fn numbered(line: &str) -> String {
    let mut seen: Vec<String> = Vec::new();
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find("obj") {
        out += &rest[..at + 3];
        rest = &rest[at + 3..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            continue;
        }
        let index = seen.iter().position(|d| *d == digits).unwrap_or_else(|| {
            seen.push(digits.clone());
            seen.len() - 1
        });
        out += &(index + 1).to_string();
        rest = &rest[digits.len()..];
    }
    out + rest
}

fn call(w: &mut World, name: &str, args: &[u64]) -> u64 {
    let ctx = w.ctx.clone();
    super::super::call(&ctx, w, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap() & 0xFFFF_FFFF
}

fn bytes(w: &mut World, data: &[u8]) -> u64 {
    let at = w.ctx.shared.borrow_mut().heap.alloc(data.len().max(8) as u32).unwrap();
    w.write_bytes(at, data).unwrap();
    u64::from(at)
}

fn slot(w: &mut World, value: u64) -> u64 {
    bytes(w, &value.to_le_bytes())
}

fn iid(w: &mut World, name: &str) -> u64 {
    bytes(w, &iid_of(name))
}

/// A FORMATETC: format, no device, DVASPECT_CONTENT, -1, tymed.
fn formatetc(w: &mut World, cf: u16, tymed: u32) -> u64 {
    let size = w.ptr_size() as usize;
    let mut b = vec![0u8; 2 * size + 12];
    b[..2].copy_from_slice(&cf.to_le_bytes());
    b[2 * size..2 * size + 4].copy_from_slice(&1u32.to_le_bytes());
    b[2 * size + 4..2 * size + 8].copy_from_slice(&(-1i32).to_le_bytes());
    b[2 * size + 8..].copy_from_slice(&tymed.to_le_bytes());
    bytes(w, &b)
}

/// The probe's world of `ptr`-byte pointers: its class objects (P1 full
/// objects, P2 IUnknown only, P3 with a cache) and its client site.
fn world(ptr: u32) -> (World, u64) {
    super::super::olereg::tests::register();
    let mut w = World::new(ptr);
    w.register(CLSID_P1, "factory1", 1, false);
    w.register(CLSID_P2, "factory2", 0, false);
    w.register(CLSID_P3, "factory3", 2, false);
    let site = w.add(Fake::Site);
    (w, site)
}

fn who(w: &World, out: u64, at: u64) -> String {
    if at == UNTOUCHED {
        return "untouched".to_owned();
    }
    let _ = out;
    w.who(at)
}

/// OleCreate as the probe calls it: `hr=... out=... log=...`, the
/// storage's class, the object's references after.
#[allow(clippy::too_many_arguments)]
fn ole_create(w: &mut World, site: u64, clsid: [u8; 16], iid_name: &str, render: u64, format: u64, with_site: bool, with_storage: bool) -> (String, String, u64) {
    let stg = w.storage();
    let c = bytes(w, &clsid);
    let riid = iid(w, iid_name);
    let out = slot(w, UNTOUCHED);
    let hr = call(w, "OleCreate", &[c, riid, render, format, if with_site { site } else { 0 }, if with_storage { stg } else { 0 }, out]);
    let got = w.ptr(out);
    let line = format!("hr={hr:08x} out={} log={}", who(w, out, got), w.take_log());
    let class = format!("class={}", crate::win32::shell::guid_text(&w.storage_class(stg)));
    (line, class, got)
}

#[test]
fn ole_create_makes_and_initializes_the_object_as_windows_does() {
    for ptr in [8, 4] {
        let cases = [
            ("none", 0, false, CLSID_P1, "IOleObject", true, true, 0),
            ("none-sitefirst", 0, false, CLSID_P1, "IOleObject", true, true, 0x2_0000),
            ("draw", 1, false, CLSID_P1, "IOleObject", true, true, 0),
            ("format-text", 2, true, CLSID_P1, "IOleObject", true, true, 0),
            ("asis", 3, false, CLSID_P1, "IOleObject", true, true, 0),
            ("unknown", 0, false, CLSID_P1, "IUnknown", true, true, 0),
            ("persiststorage", 0, false, CLSID_P1, "IPersistStorage", true, true, 0),
            ("nosite", 0, false, CLSID_P1, "IOleObject", false, true, 0),
            ("nostg", 0, false, CLSID_P1, "IOleObject", true, false, 0),
            ("minimal", 0, false, CLSID_P2, "IUnknown", true, true, 0),
            ("minimal-ole", 0, false, CLSID_P2, "IOleObject", true, true, 0),
            ("unregistered", 0, false, CLSID_PX, "IOleObject", true, true, 0),
            ("badrender", 7, false, CLSID_P1, "IOleObject", true, true, 0),
        ];
        for (label, render, with_format, clsid, iid_name, with_site, with_storage, misc) in cases {
            let (mut w, site) = world(ptr);
            w.misc = misc;
            let format = if with_format { formatetc(&mut w, 1, 1) } else { 0 };
            let (line, class, object) = ole_create(&mut w, site, clsid, iid_name, render, format, with_site, with_storage);
            let prefix = format!("olecreate {label} hr=");
            let theirs = &windows(&prefix)[prefix.len() - 3..];
            assert_eq!(numbered(&line), numbered(theirs), "{label} ({ptr}-byte pointers)");
            if with_storage {
                assert_eq!(format!("stg {label} {class}"), windows(&format!("stg {label} ")), "{label}");
            }
            if object != 0 {
                // What the program is given is its only reference.
                let (base, _) = (object & !0xFF, 0);
                assert_eq!(w.refs[&base], 1, "{label}: {}", windows(&format!("olecreate {label} release=")));
            }
        }
        // OleCreateEx with no formats; OleCreate with no out pointer.
        let (mut w, site) = world(ptr);
        let stg = w.storage();
        let (c, riid, out) = (bytes(&mut w, &CLSID_P1), iid(&mut w, "IOleObject"), slot(&mut w, 0));
        let hr = call(&mut w, "OleCreateEx", &[c, riid, 0, 0, 0, 0, 0, 0, 0, site, stg, out]);
        let got = w.ptr(out);
        assert_eq!(numbered(&format!("olecreateex none hr={hr:08x} out={} log={}", w.who(got), w.take_log())), numbered(windows("olecreateex none ")));
        assert_eq!(format!("olecreate nullout hr={:08x} log={}", call(&mut w, "OleCreate", &[c, riid, 0, 0, 0, 0, 0]), w.take_log()), windows("olecreate nullout"));
    }
}

#[test]
fn ole_create_caches_what_an_object_with_a_cache_is_to_draw() {
    for ptr in [8, 4] {
        for (label, render, cf, tymed) in [("draw", 1, 0, 0), ("format-text", 2, 1, 1), ("format-mfpict", 2, 3, 32), ("none", 0, 0, 0)] {
            let (mut w, site) = world(ptr);
            let format = if cf != 0 { formatetc(&mut w, cf, tymed) } else { 0 };
            let (line, _, _) = ole_create(&mut w, site, CLSID_P3, "IOleObject", render, format, true, true);
            let prefix = format!("r2 olecreate cache-{label} hr=");
            assert_eq!(numbered(&line), numbered(&windows(&prefix)[prefix.len() - 3..]), "{label}");
        }
        // No cache to render a format into: DV_E_CLIPFORMAT, the object closed.
        let (mut w, site) = world(ptr);
        let format = formatetc(&mut w, 3, 32);
        let (line, class, _) = ole_create(&mut w, site, CLSID_P1, "IOleObject", 2, format, true, true);
        let prefix = "r2 olecreate nocache-format-mfpict hr=";
        assert_eq!(numbered(&line), numbered(&windows(prefix)[prefix.len() - 3..]));
        assert_eq!(class, "class={16241624-1624-1624-1624-162416241601}");
    }
}

#[test]
fn objects_are_saved_and_loaded_as_windows_does() {
    for ptr in [8, 4] {
        let (mut w, site) = world(ptr);
        let o = w.object(1);
        w.take_log();
        let size = u64::from(w.ptr_size());
        let stg = w.storage();
        let line = format!("olesave same hr={:08x} log={}", call(&mut w, "OleSave", &[o + size, stg, 1]), w.take_log());
        assert_eq!(numbered(&line), numbered(windows("olesave same ")));
        assert!(windows("stg after-olesave ").starts_with(&format!("stg after-olesave class={}", crate::win32::shell::guid_text(&w.storage_class(stg)))));
        let line = format!("olesave notsame hr={:08x} log={}", call(&mut w, "OleSave", &[o + size, stg, 0]), w.take_log());
        assert_eq!(numbered(&line), numbered(windows("olesave notsame ")));
        let load = |w: &mut World, stg: u64, iid_name: &str, site: u64| {
            let (riid, out) = (iid(w, iid_name), slot(w, UNTOUCHED));
            let hr = call(w, "OleLoad", &[stg, riid, site, out]);
            let got = w.ptr(out);
            format!("hr={hr:08x} out={} log={}", if got == UNTOUCHED { "untouched".to_owned() } else { w.who(got) }, w.take_log())
        };
        let theirs = |prefix: &str| windows(prefix)[prefix.len()..].trim_start().to_owned();
        let loaded = load(&mut w, stg, "IOleObject", site);
        assert_eq!(numbered(&loaded), numbered(&theirs("oleload ")));
        let loaded = load(&mut w, stg, "IUnknown", 0);
        assert_eq!(numbered(&loaded), numbered(&theirs("oleload nosite")));
        let none = w.storage();
        assert_eq!(load(&mut w, none, "IOleObject", site), theirs("oleload classnull"));
        let minimal = w.storage();
        let p2 = bytes(&mut w, &CLSID_P2);
        call(&mut w, "WriteClassStg", &[minimal, p2]);
        assert_eq!(numbered(&load(&mut w, minimal, "IOleObject", site)), numbered(&theirs("oleload minimal")));
        // A stream: the class, then IPersistStream's.
        let s = w.stream(&[]);
        let line = format!("olesavetostream hr={:08x} log={}", call(&mut w, "OleSaveToStream", &[o + 2 * size, s]), w.take_log());
        assert_eq!(numbered(&line), numbered(windows("olesavetostream hr")));
        let hex: String = w.stream_data(s).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(format!("stm after-olesavetostream pos=20 bytes={hex}"), windows("stm after-olesavetostream "));
        w.rewind(s);
        let from_stream = |w: &mut World, s: u64, iid_name: &str| {
            let (riid, out) = (iid(w, iid_name), slot(w, UNTOUCHED));
            let hr = call(w, "OleLoadFromStream", &[s, riid, out]);
            let got = w.ptr(out);
            format!("hr={hr:08x} out={} log={}", if got == UNTOUCHED { "untouched".to_owned() } else { w.who(got) }, w.take_log())
        };
        assert_eq!(numbered(&from_stream(&mut w, s, "IOleObject")), numbered(&theirs("oleloadfromstream ")));
        let empty = w.stream(&[]);
        assert_eq!(format!("olesavetostream null hr={:08x} log={}", call(&mut w, "OleSaveToStream", &[0, empty]), w.take_log()), windows("olesavetostream null "));
        assert!(w.stream_data(empty).is_empty(), "{}", windows("stm after-olesavetostream-null "));
        assert_eq!(from_stream(&mut w, empty, "IUnknown"), theirs("oleloadfromstream classnull"));
        let p2_stream = w.stream(&CLSID_P2);
        assert_eq!(numbered(&from_stream(&mut w, p2_stream, "IUnknown")), numbered(&theirs("oleloadfromstream minimal")));
        // OleLoad of a class with a cache.
        let cached = w.storage();
        let p3 = bytes(&mut w, &CLSID_P3);
        call(&mut w, "WriteClassStg", &[cached, p3]);
        assert_eq!(numbered(&load(&mut w, cached, "IOleObject", site)), numbered(&theirs("r2 oleload cache")));
    }
}

#[test]
fn running_contained_and_visible_objects_are_told_as_windows_tells_them() {
    for ptr in [8, 4] {
        let (mut w, _) = world(ptr);
        // (Windows' objects: the full one 30, the minimal one 36.)
        let full = w.object(1);
        let minimal = w.object(0);
        w.take_log();
        let line = |w: &mut World, label: &str, name: &str, args: &[u64]| {
            let hr = call(w, name, args);
            let log = w.take_log().replace("obj1", "obj30").replace("obj2", "obj36");
            format!("{label} hr={hr:08x} log={log}")
        };
        assert_eq!(line(&mut w, "contained full-true", "OleSetContainedObject", &[full, 1]), windows("contained full-true"));
        assert_eq!(line(&mut w, "contained full-false", "OleSetContainedObject", &[full, 0]), windows("contained full-false"));
        assert_eq!(line(&mut w, "contained minimal", "OleSetContainedObject", &[minimal, 1]), windows("contained minimal"));
        assert_eq!(line(&mut w, "lockrunning full-lock", "OleLockRunning", &[full, 1, 0]), windows("lockrunning full-lock"));
        assert_eq!(line(&mut w, "lockrunning full-unlock", "OleLockRunning", &[full, 0, 1]), windows("lockrunning full-unlock"));
        let refs = w.refs[&minimal];
        let ours = line(&mut w, "lockrunning minimal-lock", "OleLockRunning", &[minimal, 1, 0]);
        assert_eq!(ours, windows("lockrunning minimal-lock").replace(" refs=0", ""));
        assert_eq!(w.refs[&minimal], refs);
        assert_eq!(line(&mut w, "isrunning full", "OleIsRunning", &[full]), windows("isrunning full"));
        assert_eq!(line(&mut w, "r2 isrunning minimal", "OleIsRunning", &[minimal]).replace("obj36", "obj54"), windows("r2 isrunning minimal"));
        // Visible: held until it is not.
        let refs = w.refs[&full];
        assert_eq!(call(&mut w, "OleNoteObjectVisible", &[full, 1]), 0);
        assert_eq!(call(&mut w, "OleNoteObjectVisible", &[full, 1]), 0);
        assert_eq!(w.refs[&full], refs + 1, "{}", windows("visible full-true"));
        assert_eq!(call(&mut w, "OleNoteObjectVisible", &[full, 0]), 0);
        assert_eq!(w.refs[&full], refs, "{}", windows("visible full-false"));
    }
}

#[test]
fn what_a_data_object_offers_decides_what_is_made_of_it() {
    let sets: [(&str, &[&str]); 17] = [
        ("none", &[]),
        ("text", &["1"]),
        ("embedded-object", &["Embedded Object"]),
        ("embed-source", &["Embed Source"]),
        ("link-source", &["Link Source"]),
        ("filename", &["FileName"]),
        ("filenamew", &["FileNameW"]),
        ("metafilepict", &["3"]),
        ("dib", &["8"]),
        ("bitmap", &["2"]),
        ("enhmetafile", &["14"]),
        ("descriptor", &["Object Descriptor"]),
        ("native-ownerlink", &["Native", "OwnerLink"]),
        ("objectlink", &["ObjectLink"]),
        ("text-dib", &["1", "8"]),
        ("hdrop", &["15"]),
        ("palette", &["9"]),
    ];
    for ptr in [8, 4] {
        for (s, (label, names)) in sets.iter().enumerate() {
            let (mut w, site) = world(ptr);
            let formats: Vec<u16> = names.iter().map(|n| n.parse().unwrap_or_else(|_| w.format(n))).collect();
            let data = w.data(&formats, 0, false);
            for (word, name) in [("querycreate", "OleQueryCreateFromData"), ("querylink", "OleQueryLinkFromData")] {
                let hr = call(&mut w, name, &[data]);
                assert_eq!(format!("{word} {label} hr={hr:08x} log={}", w.take_log()), windows(&format!("{word} {label} ")), "{ptr}");
            }
            if s < 4 || s == 7 {
                for (word, name) in [("createfromdata", "OleCreateFromData"), ("createstatic", "OleCreateStaticFromData"), ("createlinkfromdata", "OleCreateLinkFromData")] {
                    let stg = w.storage();
                    let riid = iid(&mut w, "IOleObject");
                    let out = slot(&mut w, UNTOUCHED);
                    let hr = call(&mut w, name, &[data, riid, 1, 0, site, stg, out]);
                    let got = w.ptr(out);
                    assert_eq!(format!("{word} {label} hr={hr:08x} out={} log={}", who(&w, out, got), w.take_log()), windows(&format!("{word} {label} ")));
                }
            }
        }
        let (mut w, _) = world(ptr);
        assert_eq!(format!("querycreate null hr={:08x}", call(&mut w, "OleQueryCreateFromData", &[0])), windows("querycreate null"));
    }
}

#[test]
fn ole_create_from_data_takes_the_storage_the_data_object_gives() {
    for ptr in [8, 4] {
        // A data object with IPersistStorage (Windows' object 41).
        let (mut w, site) = world(ptr);
        let persist = w.object(1);
        let data = w.data(&[], persist, false);
        w.take_log();
        let hr = call(&mut w, "OleQueryCreateFromData", &[data]);
        assert_eq!(format!("r2 querycreate persist hr={hr:08x} log={}", w.take_log()), windows("r2 querycreate persist "));
        let data = w.data(&[3], persist, false);
        let hr = call(&mut w, "OleQueryCreateFromData", &[data]);
        assert_eq!(format!("r2 querycreate persist-static hr={hr:08x} log={}", w.take_log()), windows("r2 querycreate persist-static "));
        let stg = w.storage();
        let (riid, out) = (iid(&mut w, "IOleObject"), slot(&mut w, UNTOUCHED));
        let hr = call(&mut w, "OleCreateFromData", &[data, riid, 0, 0, site, stg, out]);
        let got = w.ptr(out);
        let line = format!("r2 createfromdata persist hr={hr:08x} out={} log={}", w.who(got), w.take_log());
        assert_eq!(numbered(&line), numbered(windows("r2 createfromdata persist ")));
        assert_eq!(w.storage_class(stg), CLSID_P1);
        // Embed Source and Embedded Object filling the storage.
        for (k, name) in ["Embed Source", "Embedded Object"].iter().enumerate() {
            for render in [0, 1] {
                let (mut w, site) = world(ptr);
                let cf = w.format(name);
                let data = w.data(&[cf], 0, true);
                let stg = w.storage();
                let (riid, out) = (iid(&mut w, "IOleObject"), slot(&mut w, UNTOUCHED));
                let hr = call(&mut w, "OleCreateFromData", &[data, riid, render, 0, site, stg, out]);
                let got = w.ptr(out);
                let line = format!("r2 createfromdata fill-{k} render={render} hr={hr:08x} out={} log={}", w.who(got), w.take_log());
                assert_eq!(numbered(&line), numbered(windows(&format!("r2 createfromdata fill-{k} render={render} "))), "{name} {render}");
                assert_eq!(crate::win32::shell::guid_text(&w.storage_class(stg)), "{16241624-1624-1624-1624-162416241601}");
                assert_eq!(w.storage_streams(stg), vec![("Probe".to_owned(), b"P624".to_vec())], "{}", windows("stg r2-createfromdata-fill "));
            }
        }
    }
}

#[test]
fn a_file_that_is_not_there_is_stg_e_filenotfound() {
    let (mut w, site) = world(8);
    let file = bytes(&mut w, &super::super::testing::wide("C:\\NoSuch1624\\nosuch.txt"));
    let (riid, null) = (iid(&mut w, "IOleObject"), bytes(&mut w, &[0; 16]));
    let stg = w.storage();
    let out = slot(&mut w, UNTOUCHED);
    let hr = call(&mut w, "OleCreateFromFile", &[null, file, riid, 0, 0, site, stg, out]);
    assert_eq!(format!("createfromfile missing hr={hr:08x} out={} log={}", if w.ptr(out) == 0 { "null" } else { "obj" }, w.take_log()), windows("createfromfile missing"));
    let out = slot(&mut w, UNTOUCHED);
    let hr = call(&mut w, "OleCreateLinkToFile", &[file, riid, 0, 0, site, stg, out]);
    assert_eq!(format!("createlinktofile missing hr={hr:08x} out={} log={}", if w.ptr(out) == 0 { "null" } else { "obj" }, w.take_log()), windows("createlinktofile missing"));
}
