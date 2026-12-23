//! SetOaNoCache, LHashValOfNameSys(A), OleCreatePropertyFrame(Indirect)
//! and CreateTypeLib(2) as sa1609.c round ms1636 measured them (run
//! 51332636442; the probe's lines quoted with each test).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::{call, context, Probe};
use super::super::value::*;

const E_FAIL: u32 = 0x8000_4005;

fn ansi(p: &mut Probe, text: &[u8]) -> u64 {
    let at = p.mem().alloc(text.len() as u32 + 1);
    p.mem().write(at, text);
    at
}

fn wide(p: &mut Probe, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let at = p.mem().alloc(units.len() as u32);
    p.mem().write(at, &units);
    at
}

/// hs str 1 0409 "a" -> 00101058; NULL -> 0; the wide form the same.
#[test]
fn the_exports_hash_as_windows() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Probe::new(&ctx, ptr);
        let a = ansi(&mut p, b"A");
        let w = wide(&mut p, "a");
        let empty = ansi(&mut p, b"");
        assert_eq!(call(&mut p, "LHashValOfNameSysA", &[1, 0x409, a]), 0x0010_1058);
        assert_eq!(call(&mut p, "LHashValOfNameSys", &[1, 0x409, w]), 0x0010_1058);
        assert_eq!(call(&mut p, "LHashValOfNameSysA", &[1, 0x409, empty]), 0x0010_7015);
        assert_eq!(call(&mut p, "LHashValOfNameSysA", &[1, 0x409, 0]), 0);
        assert_eq!(call(&mut p, "LHashValOfNameSys", &[1, 0x409, 0]), 0);
        assert_eq!(call(&mut p, "SetOaNoCache", &[]), 0);
    }
}

/// pf indirect null -> 80004003, nullobjs/nullpages -> 80070057, every
/// other case 80004005 with no frame shown.
#[test]
fn property_frames_fail_as_on_windows() {
    for ptr in [4u32, 8] {
        let ctx = context(ptr);
        let mut p = Probe::new(&ctx, ptr);
        let p8 = u64::from(ptr);
        let (objects_at, pages_at) = if ptr == 8 { (32, 48) } else { (20, 28) };
        let params = p.mem().alloc(64);
        let list = p.mem().alloc(8);
        let clsid = p.mem().alloc(16);
        assert_eq!(call(&mut p, "OleCreatePropertyFrameIndirect", &[0]) as u32, E_POINTER);
        assert_eq!(call(&mut p, "OleCreatePropertyFrameIndirect", &[params]) as u32, E_FAIL, "size0");
        p.mem().put_u32(params, if ptr == 8 { 64 } else { 44 });
        assert_eq!(call(&mut p, "OleCreatePropertyFrameIndirect", &[params]) as u32, E_FAIL, "empty");
        p.mem().put_u32(params + objects_at, 1);
        assert_eq!(call(&mut p, "OleCreatePropertyFrameIndirect", &[params]) as u32, E_INVALIDARG, "nullobjs");
        p.mem().put_ptr(params + objects_at + p8, list);
        p.mem().put_u32(params + pages_at, 1);
        assert_eq!(call(&mut p, "OleCreatePropertyFrameIndirect", &[params]) as u32, E_INVALIDARG, "nullpages");
        p.mem().put_ptr(params + pages_at + p8, clsid);
        assert_eq!(call(&mut p, "OleCreatePropertyFrameIndirect", &[params]) as u32, E_FAIL, "font");
        assert_eq!(call(&mut p, "OleCreatePropertyFrame", &[0, 0, 0, 0, 1, list, 1, clsid, 0, 0, 0]) as u32, E_FAIL, "frame font");
        assert_eq!(call(&mut p, "OleCreatePropertyFrame", &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]) as u32, E_FAIL, "frame empty");
    }
}

/// createtypelib2 nullpath/nullout -> 80070057 (lib=null); a library is
/// not made here (no type library writer): E_NOTIMPL, NULL out.
#[test]
fn create_type_lib_checks_its_arguments() {
    let ctx = context(4);
    let mut p = Probe::new(&ctx, 4);
    let out = p.mem().alloc(8);
    let file = wide(&mut p, "x.tlb");
    p.mem().put_ptr(out, 5);
    for name in ["CreateTypeLib", "CreateTypeLib2"] {
        assert_eq!(call(&mut p, name, &[1, 0, out]) as u32, E_INVALIDARG);
        assert_eq!(call(&mut p, name, &[1, file, 0]) as u32, E_INVALIDARG);
        assert_eq!(call(&mut p, name, &[1, file, out]) as u32, 0x8000_4001);
        assert_eq!(p.mem().ptr_at(out), 0);
    }
}

/// The ordinals both DLLs give these.
#[test]
fn the_ordinals() {
    for (ordinal, name) in [(160, "CreateTypeLib"), (180, "CreateTypeLib2"), (165, "LHashValOfNameSys"), (166, "LHashValOfNameSysA"), (327, "SetOaNoCache"), (416, "OleCreatePropertyFrameIndirect"), (417, "OleCreatePropertyFrame")] {
        assert_eq!(super::super::ordinal_name_for(ordinal, false), Some(name));
        assert_eq!(super::super::ordinal_name_for(ordinal, true), Some(name));
    }
}
