//! `olereg` against what Windows answered (`ole1624.c`'s `reg_round`,
//! `treat_round` and round 2, run 51345924140, Server 2025 64-bit; 32-bit
//! and Server 2022 alike), the probe's classes registered as it registers
//! them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::ole_world::{probe_clsid, World, CLSID_P1, CLSID_P2, CLSID_P3, CLSID_PX};
use crate::win32::registry;
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/ole1624-windows.txt");

fn windows(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("no Windows line {prefix:?}"))
}

fn windows_all(prefix: &str) -> Vec<&'static str> {
    WINDOWS.lines().filter(|line| line.starts_with(prefix)).collect()
}

fn key(clsid: &[u8; 16]) -> String {
    format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{}", crate::win32::shell::guid_text(clsid))
}

/// The probe's `register_classes` (its verb key `x` left out: Windows
/// listed one of the verbs twice beside it, a quirk not followed here).
pub(crate) fn register() {
    let p1 = key(&CLSID_P1);
    let set = |path: &str, data: &str| registry::set_string(path, "", data.as_bytes());
    set(&p1, "Probe 1624 Object");
    set(&format!("{p1}\\AuxUserType\\2"), "Probe1624");
    set(&format!("{p1}\\AuxUserType\\3"), "Probe 1624 App");
    set(&format!("{p1}\\MiscStatus"), "17");
    set(&format!("{p1}\\MiscStatus\\4"), "33");
    set(&format!("{p1}\\MiscStatus\\8"), "0x10");
    set(&format!("{p1}\\Verb\\1"), "&Open,0,2");
    set(&format!("{p1}\\Verb\\0"), "&Edit,0,2");
    set(&format!("{p1}\\Verb\\-1"), "Show,0,0");
    set(&format!("{p1}\\Verb\\10"), "Ten,8,1");
    set(&format!("{p1}\\Verb\\2"), "Bad");
    set(&format!("{p1}\\DataFormats\\GetSet\\0"), "3,1,32,1");
    set(&format!("{p1}\\DataFormats\\GetSet\\1"), "Embed Source,1,8,3");
    set(&format!("{p1}\\DataFormats\\GetSet\\2"), "2,1,16,2");
    set(&format!("{p1}\\DataFormats\\GetSet\\3"), "Probe1624Format,4,1,3");
    set(&format!("{p1}\\ProgID"), "Probe1624.Object");
    set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Probe1624.Object\\CLSID", "{16241624-1624-1624-1624-162416241601}");
    set(&key(&CLSID_P2), "Probe 1624 Second");
    set(&key(&CLSID_P3), "Probe 1624 Third");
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

fn wide_at(w: &mut World, at: u64) -> String {
    String::from_utf16_lossy(&super::super::guidstr::read_wide(w, at))
}

fn guid_text(w: &mut World, at: u64) -> String {
    let guid: [u8; 16] = w.read_bytes(at as u32, 16).unwrap().try_into().unwrap();
    crate::win32::shell::guid_text(&guid)
}

#[test]
fn user_types_and_misc_status_are_read_as_windows_reads_them() {
    register();
    for ptr in [8, 4] {
        let mut w = World::new(ptr);
        for (name, clsid) in [("p1", CLSID_P1), ("p3", CLSID_P3), ("px", CLSID_PX)] {
            let c = bytes(&mut w, &clsid);
            for form in 0..=4 {
                let out = bytes(&mut w, &0xAAAAu64.to_le_bytes());
                let hr = call(&mut w, "OleRegGetUserType", &[c, form, out]);
                let text = w.ptr(out);
                let shown = if text == 0xAAAA { "untouched".to_owned() } else if text == 0 { "null".to_owned() } else { wide_at(&mut w, text) };
                assert_eq!(format!("usertype {name} form={form} hr={hr:08x} text={shown}"), windows(&format!("usertype {name} form={form} ")));
            }
            for aspect in [1, 2, 4, 8] {
                let out = bytes(&mut w, &0xAAAAu32.to_le_bytes());
                let hr = call(&mut w, "OleRegGetMiscStatus", &[c, aspect, out]);
                let status = w.read_u32(out as u32).unwrap();
                assert_eq!(format!("misc {name} aspect={aspect} hr={hr:08x} status={status:x}"), windows(&format!("misc {name} aspect={aspect} ")));
            }
        }
        let c = bytes(&mut w, &CLSID_P1);
        assert_eq!(format!("usertype nullout hr={:08x}", call(&mut w, "OleRegGetUserType", &[c, 1, 0])), windows("usertype nullout"));
        assert_eq!(format!("misc nullout hr={:08x}", call(&mut w, "OleRegGetMiscStatus", &[c, 1, 0])), windows("misc nullout"));
    }
}

/// One OLEVERB at `at`: `verb=N name=... flags=N attribs=N`.
fn verb_at(w: &mut World, at: u64) -> String {
    let size = u64::from(w.ptr_size());
    let verb = w.read_u32(at as u32).unwrap() as i32;
    let name = w.ptr(at + size);
    let name = wide_at(w, name);
    let flags = w.read_u32((at + 2 * size) as u32).unwrap();
    let attribs = w.read_u32((at + 2 * size + 4) as u32).unwrap();
    format!("verb={verb} name={name} flags={flags} attribs={attribs}")
}

#[test]
fn verbs_are_listed_by_number_as_on_windows() {
    register();
    for ptr in [8, 4] {
        let mut w = World::new(ptr);
        let c = bytes(&mut w, &CLSID_P1);
        let out = bytes(&mut w, &0xAAAAu64.to_le_bytes());
        let hr = call(&mut w, "OleRegEnumVerbs", &[c, out]);
        let e = w.ptr(out);
        assert_eq!(format!("verbs p1 hr={hr:08x} enum=obj"), windows("verbs p1 "));
        let theirs = windows_all("verb p1 next ");
        // Windows' second "10 Ten" came of its key `x` (not registered here).
        let theirs: Vec<&str> = theirs.iter().enumerate().filter(|&(i, _)| i != 5).map(|(_, l)| *l).collect();
        let v = bytes(&mut w, &[0; 96]);
        let got = bytes(&mut w, &[0; 8]);
        for line in theirs {
            w.write_bytes(got as u32, &99u32.to_le_bytes()).unwrap();
            let hr = call(&mut w, "OleVerbs_Next", &[e, 1, v, got]);
            let n = w.read_u32(got as u32).unwrap();
            let mut ours = format!("verb p1 next hr={hr:08x} got={n}");
            if n == 1 {
                ours += &format!(" {}", verb_at(&mut w, v));
            }
            assert_eq!(ours, line);
        }
        // Reset, Skip, Next of 4 (three left here), Skip past the end,
        // Clone from the start.
        assert_eq!(call(&mut w, "OleVerbs_Reset", &[e]), 0);
        assert_eq!(call(&mut w, "OleVerbs_Skip", &[e, 2]), 0);
        assert_eq!(call(&mut w, "OleVerbs_Next", &[e, 4, v, got]), 1);
        assert_eq!(w.read_u32(got as u32).unwrap(), 3);
        assert!(verb_at(&mut w, v).starts_with("verb=1 "), "{}", windows("verb p1 reset "));
        assert_eq!(call(&mut w, "OleVerbs_Skip", &[e, 10]), 1);
        let clone = bytes(&mut w, &[0; 8]);
        assert_eq!(call(&mut w, "OleVerbs_Clone", &[e, clone]), 0);
        let clone = w.ptr(clone);
        assert_eq!(call(&mut w, "OleVerbs_Reset", &[clone]), 0);
        assert_eq!(call(&mut w, "OleVerbs_Next", &[clone, 1, v, 0]), 0);
        assert!(verb_at(&mut w, v).starts_with("verb=-1 "));
        assert_eq!(call(&mut w, "OleVerbs_Release", &[clone]), 0);
        assert_eq!(call(&mut w, "OleVerbs_Release", &[e]), 0);
        // No Verb key; no class.
        for (name, clsid) in [("p3", CLSID_P3), ("px", CLSID_PX)] {
            let c = bytes(&mut w, &clsid);
            let hr = call(&mut w, "OleRegEnumVerbs", &[c, out]);
            assert_eq!(format!("verbs {name} hr={hr:08x} enum={}", if w.ptr(out) == 0 { "null" } else { "obj" }), windows(&format!("verbs {name} ")));
        }
    }
    // A verb keyed by a name that is not a number is verb 0 (round 2's).
    let named = probe_clsid(0xA4);
    registry::set_string(&key(&named), "", b"Probe 1624 Named");
    registry::set_string(&format!("{}\\Verb\\x", key(&named)), "", b"Named,0,2");
    let mut w = World::new(8);
    let c = bytes(&mut w, &named);
    let out = bytes(&mut w, &[0; 8]);
    let hr = call(&mut w, "OleRegEnumVerbs", &[c, out]);
    let e = w.ptr(out);
    let v = bytes(&mut w, &[0; 96]);
    let mut line = format!("r2 verbs round=0 hr={hr:08x}");
    while call(&mut w, "OleVerbs_Next", &[e, 1, v, 0]) == 0 {
        let (verb, name) = (w.read_u32(v as u32).unwrap() as i32, w.ptr(v + 8));
        let name = wide_at(&mut w, name);
        line += &format!(" [{verb} {name} {} {}]", w.read_u32(v as u32 + 16).unwrap(), w.read_u32(v as u32 + 20).unwrap());
    }
    assert_eq!(line, windows("r2 verbs round=0 "));
}

#[test]
fn formats_of_a_direction_are_listed_in_their_keys_order() {
    register();
    for ptr in [8, 4] {
        let mut w = World::new(ptr);
        let size = u64::from(w.ptr_size());
        for (name, clsid) in [("p1", CLSID_P1), ("p3", CLSID_P3), ("px", CLSID_PX)] {
            let c = bytes(&mut w, &clsid);
            for dir in 1..=2 {
                let out = bytes(&mut w, &0xAAAAu64.to_le_bytes());
                let hr = call(&mut w, "OleRegEnumFormatEtc", &[c, dir, out]);
                let e = w.ptr(out);
                assert_eq!(format!("formats {name} dir={dir} hr={hr:08x} enum={}", if e == 0 { "null" } else { "obj" }), windows(&format!("formats {name} dir={dir} ")));
                if e == 0 {
                    continue;
                }
                let f = bytes(&mut w, &[0; 32]);
                let got = bytes(&mut w, &[0; 8]);
                for line in windows_all(&format!("format {name} dir={dir} next ")) {
                    let hr = call(&mut w, "OleFormats_Next", &[e, 1, f, got]);
                    let n = w.read_u32(got as u32).unwrap();
                    let mut ours = format!("format {name} dir={dir} next hr={hr:08x} got={n}");
                    if n == 1 {
                        let (cf, tymed, aspect, lindex) = w.formatetc(f);
                        let ptd = if w.ptr(f + size) == 0 { "null" } else { "set" };
                        ours += &format!(" cf={} ptd={ptd} aspect={aspect} lindex={lindex} tymed={tymed}", w.cf_name(cf));
                    }
                    assert_eq!(ours, line);
                }
                assert_eq!(call(&mut w, "OleFormats_Release", &[e]), 0);
            }
        }
    }
}

#[test]
fn treat_as_is_kept_taken_away_and_followed_as_on_windows() {
    // Classes of this test's own: others' tests make objects of P1.
    let (old, new, other, none) = (probe_clsid(0xA1), probe_clsid(0xA2), probe_clsid(0xA3), probe_clsid(0xA9));
    for clsid in [old, new, other] {
        registry::set_string(&key(&clsid), "", b"Probe 1624 TreatAs");
    }
    let shown = |text: &str| text.replace("16241601}", "162416A1}").replace("16241602}", "162416A2}").replace("16241699}", "162416A9}");
    let mut w = World::new(8);
    let factory = w.register(new, "factory2", 0, false);
    let (o, n, x, u) = (bytes(&mut w, &old), bytes(&mut w, &new), bytes(&mut w, &other), bytes(&mut w, &none));
    let out = bytes(&mut w, &[0; 16]);
    let get = |w: &mut World, label: &str, clsid: u64| {
        let hr = call(w, "CoGetTreatAsClass", &[clsid, out]);
        format!("gettreatas {label} hr={hr:08x} new={}", guid_text(w, out))
    };
    assert_eq!(get(&mut w, "none", o), shown(windows("gettreatas none ")));
    assert_eq!(call(&mut w, "CoTreatAsClass", &[o, n]), 0);
    assert_eq!(get(&mut w, "set", o), shown(windows("gettreatas set ")));
    // CoCreateInstance and CoGetClassObject of the old class: the new one's.
    let unknown = bytes(&mut w, &[0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    let object = bytes(&mut w, &[0; 8]);
    let ctx = w.ctx.clone();
    assert_eq!(crate::win32::com::create_instance(&ctx, &mut w, &old, 0, unknown, object), 0);
    assert_eq!(w.take_log(), "factory2:QI(IClassFactory);factory2:CreateInstance(null,IUnknown);obj1.ole:QI(IUnknown)", "{}", windows("treatas create "));
    assert_eq!(crate::win32::com::get_class_object(&ctx, &mut w, &old, unknown, object), 0);
    assert_eq!(w.ptr(object), factory);
    assert_eq!(format!("treatas self hr={:08x}", call(&mut w, "CoTreatAsClass", &[o, o])), windows("treatas self"));
    assert_eq!(get(&mut w, "self", o), shown(windows("gettreatas self ")));
    call(&mut w, "CoTreatAsClass", &[o, n]);
    assert_eq!(format!("treatas null hr={:08x}", call(&mut w, "CoTreatAsClass", &[o, 0])), windows("treatas null"));
    assert_eq!(get(&mut w, "cleared", o), shown(windows("gettreatas cleared ")));
    assert_eq!(format!("treatas unregistered hr={:08x}", call(&mut w, "CoTreatAsClass", &[u, n])), windows("treatas unregistered"));
    assert_eq!(get(&mut w, "unregistered", u), shown(windows("gettreatas unregistered ")));
    assert_eq!(format!("treatas to-unregistered hr={:08x}", call(&mut w, "CoTreatAsClass", &[x, u])), windows("treatas to-unregistered"));
    assert_eq!(get(&mut w, "to-unregistered", x), shown(windows("gettreatas to-unregistered ")));
    assert_eq!(format!("gettreatas nullout hr={:08x}", call(&mut w, "CoGetTreatAsClass", &[o, 0])), windows("gettreatas nullout"));
}

#[test]
fn auto_convert_is_kept_and_taken_away() {
    let (old, new) = (probe_clsid(0xB1), probe_clsid(0xB2));
    registry::set_string(&key(&old), "", b"Probe 1624 Convert");
    let shown = |text: &str| text.replace("16241602}", "162416B2}").replace("16241601}", "162416B1}");
    let mut w = World::new(4);
    let (o, n) = (bytes(&mut w, &old), bytes(&mut w, &new));
    let out = bytes(&mut w, &[0xAA; 16]);
    assert_eq!(format!("setautoconvert hr={:08x}", call(&mut w, "OleSetAutoConvert", &[o, n])), windows("setautoconvert hr"));
    let hr = call(&mut w, "OleGetAutoConvert", &[o, out]);
    assert_eq!(format!("getautoconvert hr={hr:08x} new={}", guid_text(&mut w, out)), shown(windows("getautoconvert hr")));
    assert_eq!(format!("setautoconvert null hr={:08x}", call(&mut w, "OleSetAutoConvert", &[o, 0])), windows("setautoconvert null"));
    let hr = call(&mut w, "OleGetAutoConvert", &[o, out]);
    assert_eq!(format!("getautoconvert cleared hr={hr:08x} new={}", guid_text(&mut w, out)), windows("getautoconvert cleared"));
}
