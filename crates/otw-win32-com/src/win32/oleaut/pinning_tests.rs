//! SafeArrayAddRef, SafeArrayReleaseData, SafeArrayReleaseDescriptor,
//! SysAddRefString and SysReleaseString as sa1609.c round ms1636
//! measured them (run 51332636442, Windows Server 2025 and 2022, 32- and
//! 64-bit alike; the probe's lines quoted with each test).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::{call, context, Probe};
use super::super::value::*;
use crate::win32::dlls::Dll;
use crate::kernel::pe::ImportName;
use crate::win32::GuestMemory;

fn live(p: &Probe, block: u64) -> bool {
    p.ctx.shared.borrow().heap.size_of(block as u32).is_some()
}

fn pv(p: &mut Probe, sa: u64) -> u64 {
    let at = sa + if p.memory.ptr_size() == 8 { 16 } else { 12 };
    p.mem().ptr_at(at)
}

/// SafeArrayCreate(VT_I4, 1 dimension of `n`).
fn create(p: &mut Probe, n: u32) -> u64 {
    let bounds = p.mem().alloc(8);
    p.mem().put_u32(bounds, n);
    call(p, "SafeArrayCreate", &[u64::from(VT_I4), 1, bounds])
}

fn features(p: &mut Probe, sa: u64) -> u16 {
    p.mem().u16(sa + 2)
}

/// ms a1/a2: a created array's data is handed out and pinned; Destroy
/// zeroes it, sets pvData NULL and frees nothing; the data goes with
/// ReleaseData, the descriptor with ReleaseDescriptor.
#[test]
fn a_pinned_array_outlives_its_destroy() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Probe::new(&ctx, ptr);
        let sa = create(&mut p, 4);
        let data = pv(&mut p, sa);
        p.mem().put_u32(data, 77);
        let hidden = p.mem().read(sa - 16, 16);
        let out = p.mem().alloc(8);
        assert_eq!(call(&mut p, "SafeArrayAddRef", &[sa, out]) as u32, S_OK);
        assert_eq!(p.mem().ptr_at(out), data, "pv=data");
        assert_eq!(p.mem().read(sa - 16, 16), hidden, "the hidden bytes unchanged");
        assert_eq!(call(&mut p, "SafeArrayDestroy", &[sa]) as u32, S_OK);
        assert!(live(&p, data) && live(&p, sa - 16), "readable=1");
        assert_eq!((p.mem().u32(data), pv(&mut p, sa), features(&mut p, sa)), (0, 0, 0x0080), "value=0 pvdata=0 feat=0080");
        // destroy2=00000000 lock=00000000 get=80070057
        assert_eq!(call(&mut p, "SafeArrayDestroy", &[sa]) as u32, S_OK);
        assert_eq!(call(&mut p, "SafeArrayLock", &[sa]) as u32, S_OK);
        assert_eq!(call(&mut p, "SafeArrayUnlock", &[sa]) as u32, S_OK);
        let ix = p.mem().alloc(4);
        assert_eq!(call(&mut p, "SafeArrayGetElement", &[sa, ix, out]) as u32, E_INVALIDARG);
        call(&mut p, "SafeArrayReleaseData", &[data]);
        assert!(!live(&p, data) && live(&p, sa - 16), "reldata readable=0");
        call(&mut p, "SafeArrayReleaseDescriptor", &[sa]);
        assert!(!live(&p, sa - 16), "reldesc readable=0");
    }
}

/// ms s1/s3/a5: a vector's data is not handed out (pv=0); released before
/// the Destroy, the array is destroyed at once.
#[test]
fn released_pins_leave_destroy_as_it_was() {
    let ctx = context(4);
    let mut p = Probe::new(&ctx, 4);
    let sa = call(&mut p, "SafeArrayCreateVector", &[u64::from(VT_I4), 0, 3]);
    let out = p.mem().alloc(8);
    p.mem().put_ptr(out, 1);
    assert_eq!(call(&mut p, "SafeArrayAddRef", &[sa, out]) as u32, S_OK);
    assert_eq!((p.mem().ptr_at(out), features(&mut p, sa)), (0, 0x2080));
    call(&mut p, "SafeArrayReleaseData", &[0]);
    call(&mut p, "SafeArrayReleaseDescriptor", &[sa]);
    assert!(live(&p, sa - 16));
    assert_eq!(call(&mut p, "SafeArrayDestroy", &[sa]) as u32, S_OK);
    assert!(!live(&p, sa - 16), "destroy readable=0");
}

/// ms a3/a4: a pinned vector's Destroy clears its elements (strings
/// freed), keeps pvData and the features; the descriptor's release frees
/// it all.
#[test]
fn a_pinned_vector_keeps_its_data_until_released() {
    let ctx = context(4);
    let mut p = Probe::new(&ctx, 4);
    let sa = call(&mut p, "SafeArrayCreateVector", &[u64::from(VT_BSTR), 0, 2]);
    let data = pv(&mut p, sa);
    let s = p.mem().alloc_bstr(&[0x61]);
    p.mem().put_ptr(data, s);
    let out = p.mem().alloc(8);
    call(&mut p, "SafeArrayAddRef", &[sa, out]);
    assert_eq!(call(&mut p, "SafeArrayDestroy", &[sa]) as u32, S_OK);
    assert!(!live(&p, s - 4), "str=0");
    assert_eq!((p.mem().ptr_at(data), pv(&mut p, sa), features(&mut p, sa)), (0, data, 0x2180), "element=0 pvdata=data");
    assert!(live(&p, sa - 16));
    call(&mut p, "SafeArrayReleaseDescriptor", &[sa]);
    assert!(!live(&p, sa - 16) && !live(&p, data));
}

/// ms s4: DestroyData of a pinned vector lets the data go from the
/// descriptor (2080 -> 0080); DestroyDescriptor frees nothing until the
/// release.
#[test]
fn destroy_data_of_a_pinned_vector() {
    let ctx = context(4);
    let mut p = Probe::new(&ctx, 4);
    let sa = call(&mut p, "SafeArrayCreateVector", &[u64::from(VT_I4), 0, 3]);
    let out = p.mem().alloc(8);
    call(&mut p, "SafeArrayAddRef", &[sa, out]);
    assert_eq!(call(&mut p, "SafeArrayDestroyData", &[sa]) as u32, S_OK);
    assert_eq!(features(&mut p, sa), 0x0080);
    assert_eq!(call(&mut p, "SafeArrayDestroyDescriptor", &[sa]) as u32, S_OK);
    assert_eq!(features(&mut p, sa), 0x0080);
    assert!(live(&p, sa - 16));
    call(&mut p, "SafeArrayReleaseDescriptor", &[sa]);
    assert!(!live(&p, sa - 16));
}

/// ms s5/s6: a locked array stays locked (DISP_E_ARRAYISLOCKED); static,
/// auto and embedded data is not handed out, FIXEDSIZE user data is.
#[test]
fn locked_and_foreign_data() {
    let ctx = context(4);
    let mut p = Probe::new(&ctx, 4);
    let out = p.mem().alloc(8);
    let sa = call(&mut p, "SafeArrayCreateVector", &[u64::from(VT_I4), 0, 3]);
    call(&mut p, "SafeArrayLock", &[sa]);
    call(&mut p, "SafeArrayAddRef", &[sa, out]);
    assert_eq!(call(&mut p, "SafeArrayDestroy", &[sa]) as u32, DISP_E_ARRAYISLOCKED);
    for (flags, handed) in [(2u16, false), (1, false), (4, false), (0x10, true)] {
        let desc = p.mem().alloc(24);
        let data = p.mem().alloc(16);
        p.mem().put_u16(desc, 1);
        p.mem().put_u16(desc + 2, flags);
        p.mem().put_u32(desc + 4, 4);
        p.mem().put_ptr(desc + 12, data);
        p.mem().put_u32(desc + 16, 4);
        assert_eq!(call(&mut p, "SafeArrayAddRef", &[desc, out]) as u32, S_OK);
        assert_eq!(p.mem().ptr_at(out) == data, handed, "{flags:x}");
    }
    // nodata addref=00000000 pv=0
    let empty = p.mem().alloc(24);
    p.mem().put_u16(empty, 1);
    p.mem().put_ptr(out, 5);
    assert_eq!(call(&mut p, "SafeArrayAddRef", &[empty, out]) as u32, S_OK);
    assert_eq!(p.mem().ptr_at(out), 0);
}

/// ms b1-b5: the string's references, its hidden length untouched; the
/// last release frees it, an unreferenced one at once; NULL S_OK.
#[test]
fn string_references() {
    let ctx = context(4);
    let mut p = Probe::new(&ctx, 4);
    let s = p.mem().alloc_bstr(&[0x68, 0x69]);
    assert_eq!(call(&mut p, "SysAddRefString", &[s]) as u32, S_OK);
    assert_eq!(p.mem().u32(s - 4), 4, "the length unchanged");
    call(&mut p, "SysReleaseString", &[s]);
    assert!(live(&p, s - 4), "release readable=1");
    call(&mut p, "SysReleaseString", &[s]);
    assert!(!live(&p, s - 4));
    let t = p.mem().alloc_bstr(&[0x68]);
    call(&mut p, "SysReleaseString", &[t]);
    assert!(!live(&p, t - 4), "release-only readable=0");
    assert_eq!(call(&mut p, "SysAddRefString", &[0]) as u32, S_OK);
    call(&mut p, "SysReleaseString", &[0]);
}

/// The ordinals that differ: 32-bit 302/320/321/324/328, 64-bit
/// 353/354/355/356/357 (both DLLs' export tables, sa1609.c round ord).
#[test]
fn the_ordinals_follow_the_width() {
    let names = ["SafeArrayAddRef", "SafeArrayReleaseData", "SafeArrayReleaseDescriptor", "SysAddRefString", "SysReleaseString"];
    for (i, (o32, o64)) in [(302, 353), (320, 354), (321, 355), (324, 356), (328, 357)].into_iter().enumerate() {
        assert_eq!(super::super::ordinal_name_for(o32, false), Some(names[i]));
        assert_eq!(super::super::ordinal_name_for(o64, true), Some(names[i]));
        let dll = &super::super::DLL;
        assert_eq!(dll.late32_arg_count("OLEAUT32.dll", &ImportName::Ordinal(o32)), Some(Some(if i == 0 { 2 } else { 1 })));
        assert_eq!(dll.arg_count64("OLEAUT32.dll", &ImportName::Ordinal(o64)), Some(Some(if i == 0 { 2 } else { 1 })));
    }
    // 353 and 354 are other functions' on 32-bit (not these).
    assert_ne!(super::super::ordinal_name_for(353, false), Some("SafeArrayAddRef"));
}
