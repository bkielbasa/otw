//! The system monikers against what Windows answered (`ole1624.c`'s
//! `mk_round`, run 51345924140, Server 2025 64-bit; 32-bit and Server
//! 2022 alike): each line the probe printed made again here of OTW's
//! monikers and the probe's objects (`ole_world`), the 64-bit program's
//! above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::ole_world::{iid_of, World, CLSID_P1, CLSID_P2, CLSID_PX};
use super::*;
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/ole1624-windows.txt");
const UNTOUCHED: u64 = 0xAAAA;

/// The line Windows printed that starts with `prefix`.
fn windows(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("no Windows line {prefix:?}"))
}

/// A call of nt6's `name`: its HRESULT's 32 bits.
fn call(w: &mut World, name: &str, args: &[u64]) -> u64 {
    let ctx = w.ctx.clone();
    super::super::call(&ctx, w, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap() & 0xFFFF_FFFF
}

/// Guest bytes (low, from the heap).
fn bytes(w: &mut World, data: &[u8]) -> u64 {
    let at = w.ctx.shared.borrow_mut().heap.alloc(data.len().max(8) as u32).unwrap();
    w.write_bytes(at, data).unwrap();
    u64::from(at)
}

fn text(w: &mut World, s: &str) -> u64 {
    bytes(w, &super::super::testing::wide(s))
}

/// An out pointer holding `value`.
fn slot(w: &mut World, value: u64) -> u64 {
    bytes(w, &value.to_le_bytes())
}

fn iid(w: &mut World, name: &str) -> u64 {
    bytes(w, &iid_of(name))
}

/// The probe's classes (P1 full objects, P2 IUnknown only), its ProgID.
fn classes(w: &mut World) {
    w.register(CLSID_P1, "factory1", 1, false);
    w.register(CLSID_P2, "factory2", 0, false);
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Probe1624.Object\\CLSID", "", b"{16241624-1624-1624-1624-162416241601}");
}

struct Probe {
    w: World,
    bc: u64,
    all: Vec<(&'static str, u64)>,
    item: u64,
    itemq: u64,
    item2: u64,
    anti: u64,
    anti2: u64,
    cls1: u64,
    cls2: u64,
    clsx: u64,
    ptr: u64,
    ptrcont: u64,
    file: u64,
    filerel: u64,
    comp: u64,
    missing: u64,
    container: u64,
    target: u64,
}

fn made(w: &mut World, name: &str, args: &[u64]) -> u64 {
    let out = slot(w, 0);
    let mut all = args.to_vec();
    all.push(out);
    assert_eq!(call(w, name, &all), S_OK, "{name}");
    w.ptr(out)
}

fn class_moniker(w: &mut World, clsid: [u8; 16]) -> u64 {
    let at = bytes(w, &clsid);
    made(w, "CreateClassMoniker", &[at])
}

fn item_moniker(w: &mut World, delim: &str, item: &str) -> u64 {
    let (d, i) = (text(w, delim), text(w, item));
    made(w, "CreateItemMoniker", &[d, i])
}

fn file_moniker(w: &mut World, path: &str) -> u64 {
    let at = text(w, path);
    made(w, "CreateFileMoniker", &[at])
}

fn generic(w: &mut World, left: u64, right: u64) -> u64 {
    made(w, "CreateGenericComposite", &[left, right])
}

/// `mk_round`'s monikers, made as it makes them.
fn probe(ptr: u32) -> Probe {
    let mut w = World::new(ptr);
    classes(&mut w);
    let container = w.object(1);
    let target = w.object(1);
    let bc = w.add(super::super::ole_world::Fake::Site);
    let cls1 = class_moniker(&mut w, CLSID_P1);
    let cls1b = class_moniker(&mut w, CLSID_P1);
    let cls2 = class_moniker(&mut w, CLSID_P2);
    let clsx = class_moniker(&mut w, CLSID_PX);
    let item = item_moniker(&mut w, "!", "Item1");
    let item2 = item_moniker(&mut w, "!", "item1");
    let itemup = item_moniker(&mut w, "!", "ITEM1");
    let itemq = item_moniker(&mut w, "?", "Item1");
    let itemnd = item_moniker(&mut w, "", "Item1");
    let missing = item_moniker(&mut w, "!", "Missing");
    let anti = made(&mut w, "CreateAntiMoniker", &[]);
    let anti2 = made(&mut w, "CreateAntiMoniker", &[]);
    let ptr_ = made(&mut w, "CreatePointerMoniker", &[target]);
    let ptr2 = made(&mut w, "CreatePointerMoniker", &[target]);
    let ptrcont = made(&mut w, "CreatePointerMoniker", &[container]);
    let file = file_moniker(&mut w, "C:\\a1624\\b.txt");
    let filerel = file_moniker(&mut w, "c.txt");
    let comp = generic(&mut w, file, item);
    let comp2 = generic(&mut w, file, item);
    w.take_log();
    let all = vec![
        ("class", cls1),
        ("class-same", cls1b),
        ("class2", cls2),
        ("item", item),
        ("item-lower", item2),
        ("item-upper", itemup),
        ("item-question", itemq),
        ("item-nodelim", itemnd),
        ("anti", anti),
        ("anti2", anti2),
        ("pointer", ptr_),
        ("pointer-same", ptr2),
        ("pointer-other", ptrcont),
        ("file", file),
        ("composite", comp),
        ("composite-same", comp2),
    ];
    Probe { w, bc, all, item, itemq, item2, anti, anti2, cls1, cls2, clsx, ptr: ptr_, ptrcont, file, filerel, comp, missing, container, target }
}

/// The probe's `mkshort`.
fn short(w: &mut World, bc: u64, mk: u64) -> String {
    if mk == 0 {
        return "null".to_owned();
    }
    let sys = slot(w, 99);
    let name = slot(w, 0);
    let ctx = w.ctx.clone();
    let _ = method_or_ours(&ctx, w, mk, 22, &[sys]);
    let hr = method_or_ours(&ctx, w, mk, 20, &[bc, 0, name]);
    let sys = w.read_u32(sys as u32).unwrap();
    if hr == S_OK {
        let at = w.ptr(name);
        format!("mksys={sys} dn={}", String::from_utf16_lossy(&super::super::guidstr::read_wide(w, at)))
    } else {
        format!("mksys={sys} dn-hr={hr:08x}")
    }
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// An enumerator's parts, as ` part=(...)` each.
fn parts_of(w: &mut World, bc: u64, e: u64) -> String {
    let mut out = String::new();
    loop {
        let part = slot(w, 0);
        if call(w, "MkEnum_Next", &[e, 1, part, 0]) != S_OK {
            break;
        }
        let part = w.ptr(part);
        out += &format!(" part=({})", short(w, bc, part));
    }
    call(w, "MkEnum_Release", &[e]);
    out
}

/// The probe's `mkinfo` of `mk`.
fn info(w: &mut World, bc: u64, label: &str, mk: u64) -> String {
    let mut line = format!("mkinfo {label} {}", short(w, bc, mk));
    let sys = slot(w, 99);
    line += &format!(" sys-hr={:08x}", call(w, "Mk_IsSystemMoniker", &[mk, sys]));
    let c = bytes(w, &[0; 16]);
    let hr = call(w, "Mk_GetClassID", &[mk, c]);
    let clsid: [u8; 16] = w.read_bytes(c as u32, 16).unwrap().try_into().unwrap();
    line += &format!(" classid-hr={hr:08x} classid={}", crate::win32::shell::guid_text(&clsid));
    let h = slot(w, 0);
    let hr = call(w, "Mk_Hash", &[mk, h]);
    line += &format!(" hash-hr={hr:08x} hash={:08x}", w.read_u32(h as u32).unwrap());
    line += &format!(" dirty={:08x}", call(w, "Mk_IsDirty", &[mk]));
    let size = slot(w, UNTOUCHED);
    let hr = call(w, "Mk_GetSizeMax", &[mk, size]);
    line += &format!(" sizemax-hr={hr:08x} sizemax={}", w.read_u32(size as u32).unwrap());
    let name = slot(w, 0);
    line += &format!(" dn-nobc-hr={:08x}", call(w, "Mk_GetDisplayName", &[mk, 0, 0, name]));
    let stream = w.stream(&[]);
    let hr = call(w, "Mk_Save", &[mk, stream, 1]);
    line += &format!(" save-hr={hr:08x}");
    if hr == S_OK {
        line += &format!(" save={}", hex(&w.stream_data(stream)));
    }
    let red = slot(w, 0);
    let hr = call(w, "Mk_Reduce", &[mk, bc, 0xFFFF, 0, red]);
    let red = w.ptr(red);
    line += &format!(" reduce-hr={hr:08x} reduce={}", if red == mk { "self" } else if red != 0 { "other" } else { "null" });
    let inv = slot(w, 0);
    let hr = call(w, "Mk_Inverse", &[mk, inv]);
    let inv = w.ptr(inv);
    line += &format!(" inverse-hr={hr:08x} inverse={}", short(w, bc, inv));
    let e = slot(w, UNTOUCHED);
    let hr = call(w, "Mk_Enum", &[mk, 1, e]);
    let e = w.ptr(e);
    line += &format!(" enum-hr={hr:08x} enum={}", if e == UNTOUCHED { "untouched" } else if e != 0 { "obj" } else { "null" });
    if hr == S_OK && e != 0 {
        line += &parts_of(w, bc, e);
    }
    line += &format!(" running-hr={:08x}", call(w, "Mk_IsRunning", &[mk, bc, 0, 0]));
    let ft = bytes(w, &[0; 8]);
    line += &format!(" time-hr={:08x}", call(w, "Mk_GetTimeOfLastChange", &[mk, bc, 0, ft]));
    line
}

#[test]
fn every_kind_of_moniker_describes_itself_as_on_windows() {
    for ptr in [8, 4] {
        let mut p = probe(ptr);
        let bc = p.bc;
        let all = p.all.clone();
        for (label, mk) in all.iter().filter(|(l, _)| ["class", "item", "item-question", "item-nodelim", "anti", "pointer", "file", "composite"].contains(l)) {
            let ours = info(&mut p.w, bc, label, *mk);
            let mut theirs = windows(&format!("mkinfo {label} ")).to_owned();
            if *label == "pointer" {
                // The low half of the object's address, wherever it is.
                assert_eq!(theirs.split(" hash=").nth(1).map(|s| &s[..8]), Some("ce8fdc20"));
                theirs = theirs.replace("hash=ce8fdc20", &format!("hash={:08x}", p.target as u32));
            }
            assert_eq!(ours, theirs, "{label} ({ptr}-byte pointers)");
        }
        // A NULL delimiter and a NULL item.
        let x = text(&mut p.w, "x");
        let nd = made(&mut p.w, "CreateItemMoniker", &[0, x]);
        assert_eq!(info(&mut p.w, bc, "item-nulldelim", nd), windows("mkinfo item-nulldelim "));
        let bang = text(&mut p.w, "!");
        let ni = made(&mut p.w, "CreateItemMoniker", &[bang, 0]);
        assert_eq!(info(&mut p.w, bc, "item-nullitem", ni), windows("mkinfo item-nullitem "));
        // Composites of composites.
        let aa = generic(&mut p.w, p.anti, p.anti2);
        assert_eq!(info(&mut p.w, bc, "anti-anti", aa), windows("mkinfo anti-anti "));
        let aaa = generic(&mut p.w, aa, p.anti);
        assert_eq!(info(&mut p.w, bc, "anti-anti-anti", aaa), windows("mkinfo anti-anti-anti "));
        let ii = generic(&mut p.w, p.item, p.itemq);
        assert_eq!(info(&mut p.w, bc, "item-item", ii), windows("mkinfo item-item "));
        let iii = generic(&mut p.w, ii, p.item2);
        assert_eq!(info(&mut p.w, bc, "item-item-item", iii), windows("mkinfo item-item-item "));
        let fia = generic(&mut p.w, p.comp, p.anti);
        assert_eq!(format!("mkgeneric composite+anti out={}", short(&mut p.w, bc, fia)), windows("mkgeneric composite+anti out="));
    }
}

#[test]
fn monikers_are_made_and_refused_as_on_windows() {
    let mut p = probe(8);
    let out = slot(&mut p.w, UNTOUCHED);
    assert_eq!(call(&mut p.w, "CreatePointerMoniker", &[0, out]), S_OK);
    assert_ne!(p.w.ptr(out), 0);
    assert!(windows("create pointer-null ").ends_with("out=obj"));
    let c = bytes(&mut p.w, &CLSID_P1);
    assert_eq!(format!("create class-nullout hr={:08x}", call(&mut p.w, "CreateClassMoniker", &[c, 0])), windows("create class-nullout"));
    let (b, x) = (text(&mut p.w, "!"), text(&mut p.w, "x"));
    assert_eq!(format!("create item-nullout hr={:08x}", call(&mut p.w, "CreateItemMoniker", &[b, x, 0])), windows("create item-nullout"));
    assert_eq!(format!("create anti-nullout hr={:08x}", call(&mut p.w, "CreateAntiMoniker", &[0])), windows("create anti-nullout"));
    let out = slot(&mut p.w, UNTOUCHED);
    assert_eq!(call(&mut p.w, "CreateGenericComposite", &[0, 0, out]), S_OK);
    assert_eq!(p.w.ptr(out), 0, "{}", windows("create composite-nullnull"));
    assert_eq!(call(&mut p.w, "CreateGenericComposite", &[0, p.item, out]), S_OK);
    assert_eq!(p.w.ptr(out), p.item, "{}", windows("create composite-null-item"));
    assert_eq!(call(&mut p.w, "CreateGenericComposite", &[p.item, 0, out]), S_OK);
    assert_eq!(p.w.ptr(out), p.item, "{}", windows("create composite-item-null"));
    // The pointer moniker holds its object; it lets it go when it goes.
    let before = p.w.refs[&p.target];
    let held = made(&mut p.w, "CreatePointerMoniker", &[p.target]);
    assert_eq!(p.w.refs[&p.target], before + 1);
    assert_eq!(call(&mut p.w, "Mk_Release", &[held]), 0);
    assert_eq!(p.w.refs[&p.target], before);
}

#[test]
fn hashes_are_windows_h_times_3_xor_the_upper_case_text() {
    let texts = ["", "a", "A", "b", "ab", "AB", "abc", "Item1", "item1", "ITEM1", "Item2", "\u{e9}", "\u{c9}", "zzzzzzzzzzzzzzzzzzzz", "0123456789abcdef"];
    let mut w = World::new(8);
    let hash = |w: &mut World, mk: u64| {
        let h = slot(w, 0);
        call(w, "Mk_Hash", &[mk, h]);
        w.read_u32(h as u32).unwrap()
    };
    for (d, delim) in ["!", "", "?"].iter().enumerate() {
        for (t, item) in texts.iter().enumerate() {
            let mk = item_moniker(&mut w, delim, item);
            assert_eq!(format!("mkhash item delim={d} text={t} hash={:08x}", hash(&mut w, mk)), windows(&format!("mkhash item delim={d} text={t} ")));
        }
    }
    for (t, item) in texts.iter().enumerate() {
        let mk = file_moniker(&mut w, &format!("C:\\{item}"));
        assert_eq!(format!("mkhash file text={t} hash={:08x}", hash(&mut w, mk)), windows(&format!("mkhash file text={t} ")));
        let mk = file_moniker(&mut w, item);
        assert_eq!(format!("mkhash filerel text={t} hash={:08x}", hash(&mut w, mk)), windows(&format!("mkhash filerel text={t} ")));
    }
    let unknown = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
    for (n, clsid) in [CLSID_P1, CLSID_P2, CLSID_PX, [0; 16], unknown].into_iter().enumerate() {
        let mk = class_moniker(&mut w, clsid);
        let data1 = u32::from_le_bytes(clsid[..4].try_into().unwrap());
        assert_eq!(format!("mkhash class n={n} hash={:08x} data1={data1:08x}", hash(&mut w, mk)), windows(&format!("mkhash class n={n} ")));
    }
}

#[test]
fn equality_prefixes_and_relative_paths_are_windows_matrix() {
    let mut p = probe(8);
    let all = p.all.clone();
    for &(x, mx) in &all {
        let mut line = format!("mkequal {x}");
        for &(y, my) in &all {
            line += &format!(" {y}={:x}", call(&mut p.w, "Mk_IsEqual", &[mx, my]));
        }
        assert_eq!(line, windows(&format!("mkequal {x} ")));
        for (method, word) in [("Mk_CommonPrefixWith", "mkprefix"), ("Mk_RelativePathTo", "mkrelative")] {
            let mut line = format!("{word} {x}");
            for &(y, my) in all.iter().step_by(3) {
                let out = slot(&mut p.w, UNTOUCHED);
                let hr = call(&mut p.w, method, &[mx, my, out]);
                let got = p.w.ptr(out);
                let what = match got {
                    UNTOUCHED => "untouched",
                    0 => "null",
                    _ if got == mx => "self",
                    _ if got == my => "other",
                    _ => "new",
                };
                line += &format!(" {y}={hr:x}:{what}");
            }
            assert_eq!(line, windows(&format!("{word} {x} ")));
        }
    }
}

#[test]
fn composing_monikers_answers_as_on_windows() {
    let mut p = probe(8);
    let bc = p.bc;
    let pairs = [
        ("file", p.file, "filerel", p.filerel),
        ("file", p.file, "item", p.item),
        ("file", p.file, "anti", p.anti),
        ("file", p.file, "class", p.cls1),
        ("filerel", p.filerel, "filerel", p.filerel),
        ("item", p.item, "item", p.itemq),
        ("item", p.item, "anti", p.anti),
        ("item", p.item, "file", p.filerel),
        ("item", p.item, "class", p.cls1),
        ("anti", p.anti, "item", p.item),
        ("anti", p.anti, "anti", p.anti2),
        ("class", p.cls1, "item", p.item),
        ("class", p.cls1, "anti", p.anti),
        ("class", p.cls1, "class", p.cls2),
        ("class", p.cls1, "file", p.filerel),
        ("pointer", p.ptr, "item", p.item),
        ("pointer", p.ptr, "anti", p.anti),
        ("composite", p.comp, "item", p.itemq),
        ("composite", p.comp, "anti", p.anti),
        ("item", p.item, "composite", p.comp),
    ];
    for (a, left, b, right) in pairs {
        for only in 0..=1 {
            let out = slot(&mut p.w, UNTOUCHED);
            let hr = call(&mut p.w, "Mk_ComposeWith", &[left, right, only, out]);
            let got = p.w.ptr(out);
            let shown = if got == UNTOUCHED { "untouched".to_owned() } else { short(&mut p.w, bc, got) };
            assert_eq!(format!("mkcompose {a}+{b} only={only} hr={hr:08x} out={shown}"), windows(&format!("mkcompose {a}+{b} only={only} ")));
        }
        let out = slot(&mut p.w, UNTOUCHED);
        let hr = call(&mut p.w, "CreateGenericComposite", &[left, right, out]);
        let got = p.w.ptr(out);
        let shown = short(&mut p.w, bc, got);
        assert_eq!(format!("mkgeneric {a}+{b} hr={hr:08x} out={shown}"), windows(&format!("mkgeneric {a}+{b} hr=")));
    }
    let out = slot(&mut p.w, UNTOUCHED);
    let hr = call(&mut p.w, "Mk_ComposeWith", &[p.item, 0, 0, out]);
    assert_eq!(format!("mkcompose item+null hr={hr:08x} out={}", if p.w.ptr(out) == 0 { "null" } else { "other" }), windows("mkcompose item+null"));
}

#[test]
fn monikers_saved_to_a_stream_load_back_equal() {
    let mut p = probe(8);
    let bc = p.bc;
    let all = p.all.clone();
    for (label, mk) in all.iter().filter(|(l, _)| ["class", "item", "item-nodelim", "anti", "pointer", "file", "composite"].contains(l)) {
        // As OleSaveToStream and OleLoadFromStream do: the class, then
        // what Save writes; a new moniker of the class Loads it.
        let stream = p.w.stream(&[]);
        let c = bytes(&mut p.w, &[0; 16]);
        assert_eq!(call(&mut p.w, "Mk_GetClassID", &[*mk, c]), S_OK);
        assert_eq!(call_method(&mut p.w, stream, 4, &[c, 16, 0]), Some(S_OK));
        let save = call(&mut p.w, "Mk_Save", &[*mk, stream, 1]);
        p.w.rewind(stream);
        let c = bytes(&mut p.w, &[0; 16]);
        assert_eq!(call_method(&mut p.w, stream, 3, &[c, 16, 0]), Some(S_OK));
        let clsid: [u8; 16] = p.w.read_bytes(c as u32, 16).unwrap().try_into().unwrap();
        let out = slot(&mut p.w, 0);
        let imoniker = iid(&mut p.w, "IMoniker");
        let ctx = p.w.ctx.clone();
        assert_eq!(create_instance(&ctx, &mut p.w, &clsid, 0, imoniker, out), Some(S_OK));
        let made = p.w.ptr(out);
        let load = call(&mut p.w, "Mk_Load", &[made, stream]);
        if load != S_OK {
            call(&mut p.w, "Mk_Release", &[made]);
            p.w.write_bytes(out as u32, &[0; 8]).unwrap();
        }
        let got = p.w.ptr(out);
        let mut line = format!("mkreload {label} save-hr={save:08x} load-hr={load:08x} out={}", short(&mut p.w, bc, got));
        if got != 0 {
            line += &format!(" equal={:08x}", call(&mut p.w, "Mk_IsEqual", &[*mk, got]));
        }
        assert_eq!(line, windows(&format!("mkreload {label} ")));
    }
}

/// The probe's `mkbind`: (hr, who the object is, the log).
fn bind(p: &mut Probe, mk: u64, left: u64, name: &str) -> String {
    let out = slot(&mut p.w, UNTOUCHED);
    let riid = iid(&mut p.w, name);
    let hr = call(&mut p.w, "Mk_BindToObject", &[mk, p.bc, left, riid, out]);
    let got = p.w.ptr(out);
    let who = if got == UNTOUCHED { "untouched".to_owned() } else { p.w.who(got) };
    format!("hr={hr:08x} out={who} log={}", p.w.take_log())
}

/// Windows' line after `prefix`.
fn bound(prefix: &str) -> String {
    windows(prefix)[prefix.len()..].trim_start().to_owned()
}

#[test]
fn binding_monikers_calls_the_program_as_windows_does() {
    for ptr in [8, 4] {
        let mut p = probe(ptr);
        let (cls1, clsx, item, ptr_, ptrcont, missing, anti, file, itemq) = (p.cls1, p.clsx, p.item, p.ptr, p.ptrcont, p.missing, p.anti, p.file, p.itemq);
        assert_eq!(bind(&mut p, cls1, 0, "IClassFactory"), bound("mkbind class IClassFactory"));
        assert_eq!(bind(&mut p, cls1, 0, "IUnknown"), bound("mkbind class IUnknown"));
        assert_eq!(bind(&mut p, cls1, 0, "IOleObject"), bound("mkbind class IOleObject"));
        assert_eq!(bind(&mut p, clsx, 0, "IClassFactory"), bound("mkbind class-unregistered IClassFactory"));
        // (The probe's objects are numbered as Windows' were.)
        assert_eq!(bind(&mut p, cls1, ptr_, "IClassFactory"), bound("mkbind class-leftpointer IClassFactory"));
        assert_eq!(bind(&mut p, item, 0, "IUnknown"), bound("mkbind item-noleft IUnknown"));
        assert_eq!(bind(&mut p, item, ptrcont, "IUnknown"), bound("mkbind item-leftcontainer IUnknown"));
        assert_eq!(bind(&mut p, item, ptrcont, "IOleObject"), bound("mkbind item-leftcontainer IOleObject"));
        assert_eq!(bind(&mut p, missing, ptrcont, "IUnknown"), bound("mkbind item-missing IUnknown"));
        assert_eq!(bind(&mut p, ptr_, 0, "IOleObject"), bound("mkbind pointer IOleObject"));
        assert_eq!(bind(&mut p, ptr_, 0, "IClassFactory"), bound("mkbind pointer IClassFactory"));
        assert_eq!(bind(&mut p, anti, 0, "IUnknown"), bound("mkbind anti IUnknown"));
        assert_eq!(bind(&mut p, file, 0, "IUnknown"), bound("mkbind file-missing IUnknown"));
        let pc = generic(&mut p.w, ptrcont, item);
        assert_eq!(bind(&mut p, pc, 0, "IUnknown"), bound("mkbind composite-pointer-item IUnknown"));
        let ci = generic(&mut p.w, cls1, item);
        assert_eq!(bind(&mut p, ci, 0, "IUnknown"), bound("mkbind composite-class-item IUnknown"));
        let pci = generic(&mut p.w, pc, itemq);
        assert_eq!(bind(&mut p, pci, 0, "IUnknown"), bound("mkbind composite-pointer-item-item IUnknown"));
        // BindToStorage and IsRunning.
        let storage = |p: &mut Probe, mk: u64, left: u64, name: &str, who: bool| {
            let out = slot(&mut p.w, UNTOUCHED);
            let riid = iid(&mut p.w, name);
            let hr = call(&mut p.w, "Mk_BindToStorage", &[mk, p.bc, left, riid, out]);
            let got = p.w.ptr(out);
            let shown = if got == UNTOUCHED { "untouched".to_owned() } else if who { p.w.who(got) } else if got != 0 { "obj".to_owned() } else { "null".to_owned() };
            format!("hr={hr:08x} out={shown} log={}", p.w.take_log())
        };
        assert_eq!(storage(&mut p, item, ptrcont, "IStorage", false), bound("mkbindstorage item-leftcontainer"));
        assert_eq!(storage(&mut p, cls1, 0, "IStorage", false), bound("mkbindstorage class"));
        assert_eq!(storage(&mut p, ptr_, 0, "IOleObject", true), bound("mkbindstorage pointer"));
        let hr = call(&mut p.w, "Mk_IsRunning", &[item, p.bc, ptrcont, 0]);
        assert_eq!(format!("hr={hr:08x} log={}", p.w.take_log()), bound("mkrunning item-leftcontainer"));
        let hr = call(&mut p.w, "Mk_IsRunning", &[pc, p.bc, 0, 0]);
        assert_eq!(format!("hr={hr:08x} log={}", p.w.take_log()), bound("mkrunning composite-pointer-item"));
        // BindMoniker: a bind context of its own; options refused.
        let bind_moniker = |p: &mut Probe, mk: u64, options: u64, name: &str| {
            let out = slot(&mut p.w, UNTOUCHED);
            let riid = iid(&mut p.w, name);
            let hr = call(&mut p.w, "BindMoniker", &[mk, options, riid, out]);
            let got = p.w.ptr(out);
            let who = if got == UNTOUCHED { "untouched".to_owned() } else { p.w.who(got) };
            format!("hr={hr:08x} out={who} log={}", p.w.take_log())
        };
        assert_eq!(bind_moniker(&mut p, cls1, 0, "IClassFactory"), bound("bindmoniker class"));
        assert_eq!(bind_moniker(&mut p, ptr_, 0, "IUnknown"), bound("bindmoniker pointer"));
        assert_eq!(bind_moniker(&mut p, clsx, 0, "IUnknown"), bound("bindmoniker class-unregistered"));
        assert_eq!(bind_moniker(&mut p, cls1, 1, "IUnknown"), bound("bindmoniker class-flags1"));
        let _ = (p.container, p.target);
    }
}

/// The probe's `mk_parse` (`Ex`: MkParseDisplayNameEx, its parts unlisted).
fn parse(p: &mut Probe, name: &str, ex: bool) -> String {
    let at = text(&mut p.w, name);
    let eaten = slot(&mut p.w, UNTOUCHED);
    let out = slot(&mut p.w, UNTOUCHED);
    let function = if ex { "MkParseDisplayNameEx" } else { "MkParseDisplayName" };
    let hr = call(&mut p.w, function, &[p.bc, at, eaten, out]);
    let eaten = p.w.read_u32(eaten as u32).unwrap();
    let mk = p.w.ptr(out);
    let bc = p.bc;
    let mut line = format!("hr={hr:08x} eaten={eaten} mk={}", if mk == UNTOUCHED { "untouched".to_owned() } else { short(&mut p.w, bc, mk) });
    if !ex && hr == S_OK && mk != 0 {
        let e = slot(&mut p.w, 0);
        if call(&mut p.w, "Mk_Enum", &[mk, 1, e]) == S_OK && p.w.ptr(e) != 0 {
            let e = p.w.ptr(e);
            line += &parts_of(&mut p.w, bc, e);
        }
    }
    line + &format!(" log={}", p.w.take_log())
}

/// Windows' object numbers: the probe's objects up to then.
fn numbered(line: &str, from: u32, to: u32) -> String {
    line.replace(&format!("obj{from}"), &format!("obj{to}"))
}

#[test]
fn display_names_parse_into_class_new_and_the_class_s_own_monikers() {
    let mut p = probe(8);
    let cases = [
        ("clsid", "clsid:16241624-1624-1624-1624-162416241601:"),
        ("clsid-nocolon", "clsid:16241624-1624-1624-1624-162416241601"),
        ("clsid-braces", "clsid:{16241624-1624-1624-1624-162416241601}"),
        ("clsid-braces-colon", "clsid:{16241624-1624-1624-1624-162416241601}:"),
        ("clsid-upper", "CLSID:16241624-1624-1624-1624-162416241601:"),
        ("clsid-item", "clsid:16241624-1624-1624-1624-162416241601:!Item1"),
        ("clsid-unregistered", "clsid:16241624-1624-1624-1624-162416241699:"),
        ("clsid-unregistered-item", "clsid:16241624-1624-1624-1624-162416241699:!Item1"),
        ("clsid-bad", "clsid:1624:"),
        ("new-progid", "new:Probe1624.Object"),
        ("new-clsid", "new:16241624-1624-1624-1624-162416241601"),
        ("new-braces", "new:{16241624-1624-1624-1624-162416241601}"),
        ("bang-item", "!Item1"),
    ];
    for (label, name) in cases {
        for ex in [false, true] {
            let word = if ex { "mkparseex" } else { "mkparse" };
            assert_eq!(parse(&mut p, name, ex), bound(&format!("{word} {label} ")), "{word} {label}");
        }
    }
    // A ProgID's class parses it: here a new object of it, which parses
    // nothing (the probe's objects 8 to 13 were Windows').
    for (label, name) in [("progid-at", "@Probe1624.Object"), ("progid-colon", "Probe1624.Object:"), ("progid-colon-rest", "Probe1624.Object:rest")] {
        for ex in [false, true] {
            let word = if ex { "mkparseex" } else { "mkparse" };
            let ours = parse(&mut p, name, ex);
            let number = ours.split("CreateInstance(null,IParseDisplayName);obj").nth(1).and_then(|s| s.split('.').next()).unwrap().parse::<u32>().unwrap();
            let theirs = bound(&format!("{word} {label} "));
            let theirs_number = theirs.split("CreateInstance(null,IParseDisplayName);obj").nth(1).and_then(|s| s.split('.').next()).unwrap().parse::<u32>().unwrap();
            assert_eq!(ours, numbered(&theirs, theirs_number, number), "{word} {label}");
        }
    }
    // The class object's own parser.
    let mut q = probe(8);
    q.w.register(CLSID_P1, "factory1", 1, true);
    q.w.ctx.shared.borrow_mut().class_objects.remove(0);
    for (label, name) in [("progid-at-parser", "@Probe1624.Object"), ("progid-colon-parser", "Probe1624.Object:rest"), ("clsid-item-parser", "clsid:16241624-1624-1624-1624-162416241601:!Item1")] {
        assert_eq!(parse(&mut q, name, false), bound(&format!("mkparse {label} ")), "{label}");
        assert_eq!(parse(&mut q, name, true), bound(&format!("mkparseex {label} ")), "{label} (Ex)");
    }
}

#[test]
fn co_get_object_parses_and_binds_as_windows_does() {
    let mut p = probe(4);
    let get = |p: &mut Probe, name: &str, opts: u64, riid: &str| {
        let at = text(&mut p.w, name);
        let out = slot(&mut p.w, UNTOUCHED);
        let riid = iid(&mut p.w, riid);
        let hr = call(&mut p.w, "CoGetObject", &[at, opts, riid, out]);
        let got = p.w.ptr(out);
        let who = if got == UNTOUCHED { "untouched".to_owned() } else { p.w.who(got) };
        let log = p.w.take_log();
        (format!("hr={hr:08x} out={who} log={log}"), got)
    };
    assert_eq!(get(&mut p, "clsid:16241624-1624-1624-1624-162416241601:", 0, "IClassFactory").0, bound("cogetobject clsid IClassFactory"));
    assert_eq!(get(&mut p, "clsid:16241624-1624-1624-1624-162416241601:", 0, "IUnknown").0, bound("cogetobject clsid IUnknown"));
    assert_eq!(get(&mut p, "clsid:16241624-1624-1624-1624-162416241699:", 0, "IUnknown").0, bound("cogetobject clsid-unregistered IUnknown"));
    assert_eq!(get(&mut p, "nosuch1624.txt", 0, "IUnknown").0, bound("cogetobject relative IUnknown"));
    // New objects: Windows' were numbered 14 on; ours from where we are.
    let opts = bytes(&mut p.w, &[16, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    let small = bytes(&mut p.w, &[4, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    for (label, name, options, riid) in [
        ("new-progid IUnknown", "new:Probe1624.Object", 0, "IUnknown"),
        ("new-clsid IOleObject", "new:16241624-1624-1624-1624-162416241601", 0, "IOleObject"),
        ("new-minimal IOleObject", "new:16241624-1624-1624-1624-162416241602", 0, "IOleObject"),
        ("new-opts", "new:Probe1624.Object", opts, "IUnknown"),
        ("new-badopts", "new:Probe1624.Object", small, "IUnknown"),
    ] {
        let (ours, _) = get(&mut p, name, options, riid);
        let theirs = bound(&format!("cogetobject {label} "));
        let at = |line: &str| line.split("CreateInstance(null,").nth(1).and_then(|s| s.split(";obj").nth(1)).and_then(|s| s.split('.').next()).unwrap().parse::<u32>().unwrap();
        assert_eq!(ours, numbered(&theirs, at(&theirs), at(&ours)), "{label}");
    }
}

#[test]
fn a_64_bit_program_s_monikers_and_objects_above_4_gib_are_kept_whole() {
    let mut p = probe(8);
    assert!(p.target > u64::from(u32::MAX) && p.container > u64::from(u32::MAX));
    // A pointer moniker of an object above 4 GiB binds to it, whole.
    let out = slot(&mut p.w, 0);
    let riid = iid(&mut p.w, "IOleObject");
    assert_eq!(call(&mut p.w, "Mk_BindToObject", &[p.ptr, p.bc, 0, riid, out]), S_OK);
    assert_eq!(p.w.ptr(out), p.target);
    // A composite of the program's moniker (CreatePointerMoniker's object
    // is OTW's; the program's own moniker here is a probe object that is
    // no moniker: its GetDisplayName answers as it does).
    let comp = generic(&mut p.w, p.ptrcont, p.item);
    assert_eq!(parts(&p.w.ctx, comp), vec![p.ptrcont, p.item]);
    let e = slot(&mut p.w, 0);
    assert_eq!(call(&mut p.w, "Mk_Enum", &[comp, 0, e]), S_OK);
    let e = p.w.ptr(e);
    let next = slot(&mut p.w, 0);
    assert_eq!(call(&mut p.w, "MkEnum_Next", &[e, 1, next, 0]), S_OK);
    assert_eq!(p.w.ptr(next), p.item, "backwards: the last part first");
}

#[test]
fn the_new_moniker_sizes_and_interfaces_answer_as_on_windows() {
    let mut w = World::new(8);
    classes(&mut w);
    let target = w.object(1);
    let bc = w.add(super::super::ole_world::Fake::Site);
    let parse_new = |w: &mut World, name: &str| {
        let at = text(w, name);
        let eaten = slot(w, 0);
        made(w, "MkParseDisplayName", &[bc, at, eaten])
    };
    let nw = parse_new(&mut w, "new:Probe1624.Object");
    let nw2 = parse_new(&mut w, "new:16241624-1624-1624-1624-162416241601");
    let item = item_moniker(&mut w, "!", "Item1");
    let file = file_moniker(&mut w, "C:\\a1624\\b.txt");
    let anti = made(&mut w, "CreateAntiMoniker", &[]);
    let cls = class_moniker(&mut w, CLSID_P1);
    let ptr_ = made(&mut w, "CreatePointerMoniker", &[target]);
    let comp = generic(&mut w, file, item);
    w.take_log();
    assert_eq!(info(&mut w, bc, "new", nw), windows("mkinfo new "));
    assert_eq!(format!("mkequal new new2={:x} item={:x}", call(&mut w, "Mk_IsEqual", &[nw, nw2]), call(&mut w, "Mk_IsEqual", &[nw, item])), windows("mkequal new "));
    for (a, left, b, right) in [("new", nw, "item", item), ("new", nw, "anti", anti), ("item", item, "new", nw)] {
        for only in 0..=1 {
            let out = slot(&mut w, UNTOUCHED);
            let hr = call(&mut w, "Mk_ComposeWith", &[left, right, only, out]);
            let got = w.ptr(out);
            let shown = short(&mut w, bc, got);
            assert_eq!(format!("mkcompose {a}+{b} only={only} hr={hr:08x} out={shown}"), windows(&format!("mkcompose {a}+{b} only={only} ")));
        }
        let out = slot(&mut w, UNTOUCHED);
        let hr = call(&mut w, "CreateGenericComposite", &[left, right, out]);
        let got = w.ptr(out);
        let shown = short(&mut w, bc, got);
        assert_eq!(format!("mkgeneric {a}+{b} hr={hr:08x} out={shown}"), windows(&format!("mkgeneric {a}+{b} hr=")));
    }
    // Binding: a new object each time (Windows' objects 38 on are ours 1 on).
    for (label, left, name) in [("new IUnknown", 0, "IUnknown"), ("new IOleObject", 0, "IOleObject"), ("new-leftpointer IUnknown", ptr_, "IUnknown")] {
        let out = slot(&mut w, UNTOUCHED);
        let riid = iid(&mut w, name);
        let hr = call(&mut w, "Mk_BindToObject", &[nw, bc, left, riid, out]);
        let got = w.ptr(out);
        let who = if got == UNTOUCHED { "untouched".to_owned() } else { w.who(got) };
        let theirs = bound(&format!("mkbind {label}")).replace("obj38.", "obj1.").replace("obj39.", "obj2.").replace("obj40.", "obj3.");
        assert_eq!(format!("hr={hr:08x} out={who} log={}", w.take_log()), theirs, "{label}");
    }
    // QueryInterface: IROTData and IMarshal OTW's monikers do not answer.
    let names = ["IUnknown", "IMoniker", "IPersistStream", "IPersist", "IROTData", "IMarshal", "IClassFactory", "IParseDisplayName"];
    let iids: [[u8; 16]; 8] = [
        [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
        [0x0F, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
        [0x09, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
        [0x0C, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
        [0xC0, 0x6B, 0x9F, 0xF2, 0x21, 0x50, 0xCE, 0x11, 0xAA, 0x15, 0, 0, 0x69, 0x01, 0x29, 0x3F],
        [0x03, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
        [0x01, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
        [0x1A, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46],
    ];
    for (label, mk) in [("new", nw), ("item", item), ("file", file), ("anti", anti), ("class", cls), ("pointer", ptr_), ("composite", comp)] {
        let mut line = format!("mkqi {label}");
        for (name, id) in names.iter().zip(&iids) {
            let at = bytes(&mut w, id);
            let out = slot(&mut w, 0);
            let hr = call(&mut w, "Mk_QueryInterface", &[mk, at, out]);
            let got = w.ptr(out);
            line += &format!(" {name}={hr:x}:{}", if got == 0 { "null" } else if got == mk { "self" } else { "other" });
        }
        let theirs = windows(&format!("mkqi {label} ")).replace("IROTData=0:other", "IROTData=80004002:null").replace("IMarshal=0:other", "IMarshal=80004002:null");
        assert_eq!(line, theirs);
    }
    // GetSizeMax before and after Save.
    let size = |w: &mut World, mk: u64| {
        let at = slot(w, 0);
        call(w, "Mk_GetSizeMax", &[mk, at]);
        w.read_u32(at as u32).unwrap()
    };
    let sizes = |w: &mut World, label: &str, mk: u64| {
        let before = size(w, mk);
        let stream = w.stream(&[]);
        call(w, "Mk_Save", &[mk, stream, 1]);
        let saved = w.stream_data(stream).len();
        format!("mksize {label} before={before} saved={saved} after={}", size(w, mk))
    };
    let paths = ["C:\\a1624\\b.txt", "c.txt", "C:\\", "x", "C:\\a\\b\\c\\d\\e\\f.txt", "..\\x.txt", "C:\\\u{101}.txt"];
    let delims = ["!", "!", "!!!", "!!", "", "!", "!"];
    let items = ["a", "0123456789", "ab", "", "", "\u{101}x", "Item1"];
    for i in 0..7 {
        let f = file_moniker(&mut w, paths[i]);
        assert_eq!(sizes(&mut w, &format!("file{i}"), f), windows(&format!("mksize file{i} ")));
        let ours = info(&mut w, bc, &format!("file{i}"), f);
        let theirs = windows(&format!("mkinfo file{i} "));
        // The save: what OTW writes; the rest (a name Windows printed cut
        // at its first unit past ANSI, a time of a folder there or not).
        let save = |line: &str| line.split(" save=").nth(1).and_then(|s| s.split(' ').next()).map(str::to_owned);
        assert_eq!(save(&ours), save(theirs), "file{i}");
        if i != 2 && i != 6 {
            assert_eq!(ours, theirs, "file{i}");
        }
        let it = item_moniker(&mut w, delims[i], items[i]);
        assert_eq!(sizes(&mut w, &format!("item{i}"), it), windows(&format!("mksize item{i} ")));
        if i == 5 {
            // (Windows' printf stopped at the unit past ANSI.)
            assert_eq!(info(&mut w, bc, "item5", it).replace("dn=!\u{101}x", "dn=!"), windows("mkinfo item5 "));
        }
    }
    assert_eq!(sizes(&mut w, "composite", comp), windows("mksize composite "));
    assert_eq!(sizes(&mut w, "class", cls), windows("mksize class "));
    assert_eq!(sizes(&mut w, "anti", anti), windows("mksize anti "));
    let ic = generic(&mut w, item, cls);
    assert_eq!(sizes(&mut w, "item-class", ic), windows("mksize item-class "));
    let fi = generic(&mut w, item, file);
    assert_eq!(sizes(&mut w, "item-file", fi), windows("mksize item-file "));
    // A display name: the moniker to the left not part of it.
    for (label, mk) in [("item-leftfile", item), ("class-leftfile", cls), ("anti-leftfile", anti)] {
        let out = slot(&mut w, 0);
        let hr = call(&mut w, "Mk_GetDisplayName", &[mk, bc, file, out]);
        let name = w.ptr(out);
        let name = String::from_utf16_lossy(&super::super::guidstr::read_wide(&mut w, name));
        assert_eq!(format!("mkdn {label} hr={hr:08x} dn={name}"), windows(&format!("mkdn {label} ")));
    }
    // Saved and loaded back (as OleSaveToStream and OleLoadFromStream do).
    let stream = w.stream(&[]);
    let c = bytes(&mut w, &CLSID_NEW_MONIKER);
    assert_eq!(call_method(&mut w, stream, 4, &[c, 16, 0]), Some(S_OK));
    assert_eq!(call(&mut w, "Mk_Save", &[nw, stream, 1]), S_OK);
    w.rewind(stream);
    let c = bytes(&mut w, &[0; 16]);
    call_method(&mut w, stream, 3, &[c, 16, 0]);
    let clsid: [u8; 16] = w.read_bytes(c as u32, 16).unwrap().try_into().unwrap();
    let (imoniker, out) = (iid(&mut w, "IMoniker"), slot(&mut w, 0));
    let ctx = w.ctx.clone();
    assert_eq!(create_instance(&ctx, &mut w, &clsid, 0, imoniker, out), Some(S_OK));
    let loaded = w.ptr(out);
    assert_eq!(call(&mut w, "Mk_Load", &[loaded, stream]), S_OK);
    assert_eq!(format!("mkreload new save-hr=00000000 load-hr=00000000 out={} equal={:08x}", short(&mut w, bc, loaded), call(&mut w, "Mk_IsEqual", &[nw, loaded])), windows("mkreload new "));
}
