//! `olestg` against what Windows answered (`ole1624.c`'s `stg_round` and
//! round 2, run 51345924140, Server 2025 64-bit; 32-bit and Server 2022
//! alike), of the probe's storages and streams (`ole_world`'s, above 4 GiB
//! for a 64-bit program).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::ole_world::{probe_clsid, World, CLSID_P1, CLSID_P2, CLSID_P3, CLSID_PX};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/ole1624-windows.txt");

fn windows(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("no Windows line {prefix:?}"))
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

fn text(w: &mut World, s: &str) -> u64 {
    bytes(w, &super::super::testing::wide(s))
}

fn guid_text(w: &mut World, at: u64) -> String {
    let guid: [u8; 16] = w.read_bytes(at as u32, 16).unwrap().try_into().unwrap();
    crate::win32::shell::guid_text(&guid)
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// The probe's `dumpstg`: the class, then each stream in a compound
/// file's order (shorter names first).
pub(super) fn dump(w: &World, label: &str, storage: u64) -> String {
    let mut line = format!("stg {label} class={}", crate::win32::shell::guid_text(&w.storage_class(storage)));
    let mut streams = w.storage_streams(storage);
    streams.sort_by_key(|(name, _)| (name.encode_utf16().count(), name.to_uppercase()));
    for (name, data) in streams {
        let name: String = name.chars().map(|c| if (c as u32) < 0x20 { format!("\\x{:02x}", c as u32) } else { c.to_string() }).collect();
        line += &format!(" [{name} type=2 size={} data={}]", data.len(), hex(&data));
    }
    line
}

fn register() {
    super::super::olereg::tests::register();
}

#[test]
fn a_storage_s_class_and_a_stream_s_are_read_and_written_as_on_windows() {
    for ptr in [8, 4] {
        let mut w = World::new(ptr);
        let stg = w.storage();
        let c = bytes(&mut w, &[0xAA; 16]);
        let hr = call(&mut w, "ReadClassStg", &[stg, c]);
        assert_eq!(format!("readclassstg fresh hr={hr:08x} clsid={}", guid_text(&mut w, c)), windows("readclassstg fresh "));
        let p1 = bytes(&mut w, &CLSID_P1);
        assert_eq!(format!("writeclassstg hr={:08x}", call(&mut w, "WriteClassStg", &[stg, p1])), windows("writeclassstg "));
        let hr = call(&mut w, "ReadClassStg", &[stg, c]);
        assert_eq!(format!("readclassstg hr={hr:08x} clsid={}", guid_text(&mut w, c)), windows("readclassstg hr="));
        assert_eq!(format!("readclassstg nullout hr={:08x}", call(&mut w, "ReadClassStg", &[stg, 0])), windows("readclassstg nullout"));
        assert_eq!(format!("readclassstg nullstg hr={:08x}", call(&mut w, "ReadClassStg", &[0, c])), windows("readclassstg nullstg"));
        // A stream: 16 bytes where it is.
        let s = w.stream(&[]);
        assert_eq!(format!("readclassstm empty hr={:08x}", call(&mut w, "ReadClassStm", &[s, c])), windows("readclassstm empty"));
        assert_eq!(format!("writeclassstm hr={:08x}", call(&mut w, "WriteClassStm", &[s, p1])), windows("writeclassstm hr"));
        assert_eq!(format!("stm after-writeclassstm pos=16 bytes={}", hex(&w.stream_data(s))), windows("stm after-writeclassstm "));
        w.rewind(s);
        let hr = call(&mut w, "ReadClassStm", &[s, c]);
        assert_eq!(format!("readclassstm hr={hr:08x} clsid={}", guid_text(&mut w, c)), windows("readclassstm hr="));
        assert_eq!(format!("readclassstm null hr={:08x}", call(&mut w, "ReadClassStm", &[0, c])), windows("readclassstm null"));
        assert_eq!(format!("writeclassstm null hr={:08x}", call(&mut w, "WriteClassStm", &[0, c])), windows("writeclassstm null"));
    }
}

/// ReadFmtUserTypeStg as the probe prints it.
fn read_fmt(w: &mut World, stg: u64) -> (u64, u16, Option<String>) {
    let (cf, user) = (bytes(w, &0xAAAAu32.to_le_bytes()), bytes(w, &0xAAAAu64.to_le_bytes()));
    let hr = call(w, "ReadFmtUserTypeStg", &[stg, cf, user]);
    let cf = w.read_bytes(cf as u32, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap();
    let user = w.ptr(user);
    let user = (user != 0).then(|| String::from_utf16_lossy(&super::super::guidstr::read_wide(w, user)));
    (hr, cf, user)
}

#[test]
fn comp_obj_holds_the_class_user_type_format_and_prog_id_as_on_windows() {
    register();
    for ptr in [8, 4] {
        let mut w = World::new(ptr);
        let stg = w.storage();
        let p1 = bytes(&mut w, &CLSID_P1);
        call(&mut w, "WriteClassStg", &[stg, p1]);
        let (hr, cf, user) = read_fmt(&mut w, stg);
        assert_eq!(format!("readfmt fresh hr={hr:08x} cf={cf:x} user={}", if user.is_some() { "set" } else { "null" }), windows("readfmt fresh "));
        let t = text(&mut w, "Probe 1624 Type");
        assert_eq!(format!("writefmt text hr={:08x}", call(&mut w, "WriteFmtUserTypeStg", &[stg, 1, t])), windows("writefmt text"));
        assert_eq!(dump(&w, "after-writefmt-text", stg), windows("stg after-writefmt-text "));
        let (hr, cf, user) = read_fmt(&mut w, stg);
        assert_eq!(format!("readfmt text hr={hr:08x} cf={cf:x} user={}", user.unwrap()), windows("readfmt text "));
        let registered = w.format("Probe1624Format");
        let second = text(&mut w, "Second");
        assert_eq!(format!("writefmt registered hr={:08x}", call(&mut w, "WriteFmtUserTypeStg", &[stg, u64::from(registered), second])), windows("writefmt registered"));
        assert_eq!(dump(&w, "after-writefmt-registered", stg), windows("stg after-writefmt-registered "));
        let (hr, cf, user) = read_fmt(&mut w, stg);
        assert_eq!(format!("readfmt registered hr={hr:08x} cf={} user={}", w.cf_name(cf), user.unwrap()), windows("readfmt registered "));
        // No user type: the one before kept.
        assert_eq!(format!("writefmt zero-null hr={:08x}", call(&mut w, "WriteFmtUserTypeStg", &[stg, 0, 0])), windows("writefmt zero-null"));
        assert_eq!(dump(&w, "after-writefmt-zero", stg), windows("stg after-writefmt-zero "));
        let (hr, cf, user) = read_fmt(&mut w, stg);
        assert_eq!(format!("readfmt zero-null hr={hr:08x} cf={cf:x} user={}", if user.is_some() { "set" } else { "null" }), windows("readfmt zero-null "));
        // Storages of other classes: a ProgID only from the registry.
        for (name, clsid) in [("null", [0; 16]), ("p3", CLSID_P3), ("p2", CLSID_P2), ("px", CLSID_PX)] {
            let stg = w.storage();
            let c = bytes(&mut w, &clsid);
            call(&mut w, "WriteClassStg", &[stg, c]);
            for (kind, cf, user) in [("zero", 0, 0), ("text", 1, text(&mut w, "T"))] {
                let label = format!("fmt-{name}-{kind}");
                assert_eq!(format!("r2 writefmt {label} hr={:08x}", call(&mut w, "WriteFmtUserTypeStg", &[stg, cf, user])), windows(&format!("r2 writefmt {label} ")));
                assert_eq!(dump(&w, &label, stg), windows(&format!("stg {label} ")));
            }
        }
        // A user type past the ANSI code page: best fit.
        let stg = w.storage();
        call(&mut w, "WriteClassStg", &[stg, p1]);
        let wide = text(&mut w, "\u{101} wide");
        call(&mut w, "WriteFmtUserTypeStg", &[stg, 1, wide]);
        assert_eq!(dump(&w, "fmt-wide", stg), windows("stg fmt-wide "));
        let (hr, _, user) = read_fmt(&mut w, stg);
        assert_eq!(format!("r2 readfmt wide hr={hr:08x} user={}", user.unwrap()), windows("r2 readfmt wide "));
    }
}

#[test]
fn the_convert_bit_is_kept_in_the_ole_stream() {
    for ptr in [8, 4] {
        let mut w = World::new(ptr);
        let stg = w.storage();
        assert_eq!(format!("getconvert fresh hr={:08x}", call(&mut w, "GetConvertStg", &[stg])), windows("getconvert fresh"));
        assert_eq!(format!("setconvert true hr={:08x}", call(&mut w, "SetConvertStg", &[stg, 1])), windows("setconvert true"));
        assert_eq!(dump(&w, "after-setconvert-true", stg), windows("stg after-setconvert-true "));
        assert_eq!(format!("getconvert set hr={:08x}", call(&mut w, "GetConvertStg", &[stg])), windows("getconvert set"));
        assert_eq!(format!("setconvert false hr={:08x}", call(&mut w, "SetConvertStg", &[stg, 0])), windows("setconvert false"));
        assert_eq!(dump(&w, "after-setconvert-false", stg), windows("stg after-setconvert-false "));
        assert_eq!(format!("getconvert cleared hr={:08x}", call(&mut w, "GetConvertStg", &[stg])), windows("getconvert cleared"));
        assert_eq!(format!("getconvert null hr={:08x}", call(&mut w, "GetConvertStg", &[0])), windows("getconvert null"));
        let stg = w.storage();
        assert_eq!(format!("setconvert fresh-false hr={:08x}", call(&mut w, "SetConvertStg", &[stg, 0])), windows("setconvert fresh-false"));
        assert_eq!(dump(&w, "after-setconvert-fresh-false", stg), windows("stg after-setconvert-fresh-false "));
    }
}

#[test]
fn ole_do_auto_convert_makes_the_storage_the_new_class_s() {
    register();
    // A class of this test's own converts (the probe's P1 to P2); its
    // ProgID and P2's name as the probe's.
    let (old, new) = (probe_clsid(0xC1), probe_clsid(0xC2));
    let key = |clsid: &[u8; 16]| format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{}", crate::win32::shell::guid_text(clsid));
    crate::win32::registry::set_string(&key(&old), "", b"Probe 1624 Object");
    crate::win32::registry::set_string(&format!("{}\\ProgID", key(&old)), "", b"Probe1624.Object");
    crate::win32::registry::set_string(&key(&new), "", b"Probe 1624 Second");
    let shown = |text: &str| text.replace("16241601}", "162416C1}").replace("16241602}", "162416C2}");
    let mut w = World::new(8);
    let stg = w.storage();
    let out = bytes(&mut w, &[0xAA; 16]);
    let hr = call(&mut w, "OleDoAutoConvert", &[stg, out]);
    assert_eq!(format!("autoconvert fresh hr={hr:08x} new={}", guid_text(&mut w, out)), windows("autoconvert fresh "));
    let (o, n) = (bytes(&mut w, &old), bytes(&mut w, &new));
    call(&mut w, "WriteClassStg", &[stg, o]);
    let t = text(&mut w, "Probe 1624 Type");
    call(&mut w, "WriteFmtUserTypeStg", &[stg, 1, t]);
    let hr = call(&mut w, "OleDoAutoConvert", &[stg, out]);
    assert_eq!(format!("autoconvert none hr={hr:08x} new={}", guid_text(&mut w, out)), shown(windows("autoconvert none ")));
    assert_eq!(call(&mut w, "OleSetAutoConvert", &[o, n]), 0);
    let hr = call(&mut w, "OleDoAutoConvert", &[stg, out]);
    assert_eq!(format!("autoconvert set hr={hr:08x} new={}", guid_text(&mut w, out)), shown(windows("autoconvert set ")));
    let theirs = windows("stg after-autoconvert ").replace("2416241624162416162416241624160", "241624162416241616241624162416c").replace("16241602}", "162416C2}");
    assert_eq!(dump(&w, "after-autoconvert", stg), theirs);
    assert_eq!(format!("autoconvert nullstg hr={:08x}", call(&mut w, "OleDoAutoConvert", &[0, out])), windows("autoconvert nullstg"));
    call(&mut w, "OleSetAutoConvert", &[o, 0]);
}
