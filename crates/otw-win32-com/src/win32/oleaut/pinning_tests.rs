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

/// sa1609.c round bs1683 (run 51372467743, Windows Server 2025 and 2022,
/// 32- and 64-bit alike): what lets go of a string SysAddRefString added
/// a reference to.
const BS1683: &str = include_str!("testdata/sa1609-bs1683-windows.txt");

fn windows_bs(case: &str) -> &'static str {
    BS1683.lines().find(|l| l.starts_with(&format!("bs {case} "))).unwrap_or_else(|| panic!("{case}"))
}

/// OLE32's OLEAUT32 entry points (`ole.rs`): SysAllocStringLen,
/// SysFreeString, SysReAllocString, SysStringLen.
fn ole(p: &mut Probe, name: &str, args: &[u64]) -> u64 {
    let ctx = p.ctx;
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    let name = ImportName::ByName(name.into());
    u64::from(crate::win32::ole::dispatch(ctx, p, "OLEAUT32.dll", &name, &narrow).unwrap().value)
}

/// The probe's big string: SysAllocStringLen(NULL, 2 MiB), 'x' first.
fn big(p: &mut Probe) -> u64 {
    let s = ole(p, "SysAllocStringLen", &[0, 2 * 1024 * 1024]);
    assert_ne!(s, 0);
    p.mem().put_u16(s, 0x78);
    s
}

fn r(p: &Probe, s: u64) -> u8 {
    u8::from(live(p, s - 4))
}

/// bs f1-f3: SysFreeString takes one reference away as SysReleaseString
/// does: a string with one added stays (its length and text too), the
/// next free frees it; with two added, the third free; one added again
/// after a free is kept.
#[test]
fn sys_free_string_takes_one_reference_away() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Probe::new(&ctx, ptr);
        let b = big(&mut p);
        call(&mut p, "SysAddRefString", &[b]);
        ole(&mut p, "SysFreeString", &[b]);
        let mut line = format!("bs f1 add free r={}", r(&p, b));
        line += &format!(" len={} c={:04x}", ole(&mut p, "SysStringLen", &[b]), p.mem().u16(b));
        ole(&mut p, "SysFreeString", &[b]);
        line += &format!(" free r={}", r(&p, b));
        assert_eq!(line, windows_bs("f1"), "{ptr}");

        let b = big(&mut p);
        call(&mut p, "SysAddRefString", &[b]);
        call(&mut p, "SysAddRefString", &[b]);
        let mut line = String::from("bs f2 add add");
        for _ in 0..3 {
            ole(&mut p, "SysFreeString", &[b]);
            line += &format!(" free r={}", r(&p, b));
        }
        assert_eq!(line, windows_bs("f2"), "{ptr}");

        let b = big(&mut p);
        call(&mut p, "SysAddRefString", &[b]);
        ole(&mut p, "SysFreeString", &[b]);
        let hr = call(&mut p, "SysAddRefString", &[b]);
        let mut line = format!("bs f3 add free add={hr:08x} r={}", r(&p, b));
        call(&mut p, "SysReleaseString", &[b]);
        line += &format!(" rel r={}", r(&p, b));
        ole(&mut p, "SysFreeString", &[b]);
        line += &format!(" free r={}", r(&p, b));
        assert_eq!(line, windows_bs("f3"), "{ptr}");
    }
}

/// bs f4-f6: VariantClear of a VT_BSTR, SysReAllocString over the string
/// and SafeArrayDestroy of a BSTR array holding it each take one
/// reference away: the string stays until SysReleaseString.
#[test]
fn variant_clear_realloc_and_destroy_take_one_reference_away() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Probe::new(&ctx, ptr);
        let b = big(&mut p);
        call(&mut p, "SysAddRefString", &[b]);
        let v = p.mem().alloc(24);
        p.mem().put_u16(v, VT_BSTR);
        p.mem().put_ptr(v + 8, b);
        let hr = call(&mut p, "VariantClear", &[v]);
        let mut line = format!("bs f4 add variantclear={hr:08x} vt={} r={}", p.mem().u16(v), r(&p, b));
        call(&mut p, "SysReleaseString", &[b]);
        line += &format!(" rel r={}", r(&p, b));
        assert_eq!(line, windows_bs("f4"), "{ptr}");

        let b = big(&mut p);
        let c = p.mem().alloc(8);
        p.mem().put_ptr(c, b);
        let text = p.mem().alloc(8);
        for (i, unit) in [0x6E, 0x65, 0x77, 0].into_iter().enumerate() {
            p.mem().put_u16(text + 2 * i as u64, unit);
        }
        call(&mut p, "SysAddRefString", &[b]);
        let ok = ole(&mut p, "SysReAllocString", &[c, text]);
        let new = p.mem().ptr_at(c);
        let mut line = format!("bs f5 add realloc={ok} same={} r={} new={}", u8::from(new == b), r(&p, b), ole(&mut p, "SysStringLen", &[new]));
        call(&mut p, "SysReleaseString", &[b]);
        line += &format!(" rel r={}", r(&p, b));
        assert_eq!(line, windows_bs("f5"), "{ptr}");

        let sa = call(&mut p, "SafeArrayCreateVector", &[u64::from(VT_BSTR), 0, 1]);
        let b = big(&mut p);
        let data = pv(&mut p, sa);
        p.mem().put_ptr(data, b);
        call(&mut p, "SysAddRefString", &[b]);
        let hr = call(&mut p, "SafeArrayDestroy", &[sa]);
        let mut line = format!("bs f6 add destroy={hr:08x} r={}", r(&p, b));
        call(&mut p, "SysReleaseString", &[b]);
        line += &format!(" rel r={}", r(&p, b));
        assert_eq!(line, windows_bs("f6"), "{ptr}");
    }
}

/// bs f7 (its first half; OTW keeps no cache of freed strings): a small
/// string with a reference added and freed is not handed out again by the
/// next SysAllocString, its text and length intact.
#[test]
fn a_freed_string_with_a_reference_is_not_handed_out_again() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Probe::new(&ctx, ptr);
        let hello = p.mem().alloc(12);
        let world = p.mem().alloc(12);
        for (i, (h, w)) in "hello\0".encode_utf16().zip("world\0".encode_utf16()).enumerate() {
            p.mem().put_u16(hello + 2 * i as u64, h);
            p.mem().put_u16(world + 2 * i as u64, w);
        }
        let b = ole(&mut p, "SysAllocString", &[hello]);
        call(&mut p, "SysAddRefString", &[b]);
        ole(&mut p, "SysFreeString", &[b]);
        let c = ole(&mut p, "SysAllocString", &[world]);
        let line = format!("bs f7 add free next-same={} text={:04x}{:04x} len={}", u8::from(c == b), p.mem().u16(b), p.mem().u16(b + 2), ole(&mut p, "SysStringLen", &[b]));
        assert!(windows_bs("f7").starts_with(&format!("{line} ")), "{ptr}: {line}");
    }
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
