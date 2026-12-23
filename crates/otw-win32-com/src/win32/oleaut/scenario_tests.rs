//! sa1609.c's SAFEARRAY, error object and VARIANT copy rounds (sa, ei,
//! vc and r3's NULL element) done again here, step for step, printing
//! what the probe printed; the lines must be `testdata`'s, for 32- and
//! 64-bit processes (runs 51309562041 and 51310168241). The probe's
//! counted IUnknown and IRecordInfo are `test_support::Probe`'s, its
//! second thread the probe's thread 2.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::{call, context, kept, quote, show, Probe, REC, UNK};
use super::value::*;
use crate::win32::GuestMemory;

/// What a scenario printed, line by line.
struct Out(Vec<String>, String);

impl Out {
    fn new() -> Out {
        Out(Vec::new(), String::new())
    }
    fn put(&mut self, text: &str) {
        self.1.push_str(text);
    }
    fn end(&mut self) {
        let line = core::mem::take(&mut self.1);
        self.0.push(line);
    }
    fn line(&mut self, text: String) {
        self.put(&text);
        self.end();
    }
}

fn compare(prefix: &str, ptr: u32, got: &[String]) {
    let want: Vec<String> = kept(ptr).into_iter().filter(|l| l.starts_with(prefix)).collect();
    for (i, (g, w)) in got.iter().zip(&want).enumerate() {
        assert_eq!(g, w, "line {} of {prefix:?} (ptr {ptr})", i + 1);
    }
    assert_eq!(got.len(), want.len(), "{prefix:?} lines (ptr {ptr})");
}

fn h(value: u64) -> String {
    format!("{:08x}", value as u32)
}

fn alloc(p: &mut Probe, size: u32) -> u64 {
    p.mem().alloc(size)
}

fn ptr_at(p: &mut Probe, at: u64) -> u64 {
    p.mem().ptr_at(at)
}

fn put_ptr(p: &mut Probe, at: u64, value: u64) {
    p.mem().put_ptr(at, value)
}

fn u32_at(p: &mut Probe, at: u64) -> u32 {
    p.mem().u32(at)
}

fn put_u32(p: &mut Probe, at: u64, value: u32) {
    p.mem().put_u32(at, value)
}

fn bstr(p: &mut Probe, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    p.mem().alloc_bstr(&units)
}

fn put_bstr(p: &mut Probe, at: u64) -> String {
    match p.mem().bstr(at) {
        None => "S:NULL".into(),
        Some(units) => format!("S:{}", quote(&units)),
    }
}

fn put_value(p: &mut Probe, at: u64) -> String {
    let mut mem = p.mem();
    let (vt, value) = read_variant(&mut mem, at);
    value.map_or_else(|| format!("VT:{vt}"), |v| show(&v))
}

fn guid_text(bytes: &[u8]) -> String {
    let d1 = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    let tail: String = bytes[8..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{d1:08x}-{d2:04x}-{d3:04x}-{}-{}", &tail[..4], &tail[4..])
}

fn guid(p: &mut Probe, at: u64) -> String {
    let bytes = p.mem().read(at, 16);
    guid_text(&bytes)
}

/// A GUID {d1-1609-1609-0102-030405060708} in guest memory.
fn mine(p: &mut Probe, d1: u32) -> u64 {
    let at = alloc(p, 16);
    let mut bytes = d1.to_le_bytes().to_vec();
    bytes.extend([0x09, 0x16, 0x09, 0x16, 1, 2, 3, 4, 5, 6, 7, 8]);
    p.mem().write(at, &bytes);
    at
}

/// A descriptor's fields (32- and 64-bit layouts).
struct Desc {
    ptr: u64,
}

impl Desc {
    fn data(&self) -> u64 {
        if self.ptr == 8 {
            16
        } else {
            12
        }
    }
    fn bounds(&self) -> u64 {
        if self.ptr == 8 {
            24
        } else {
            16
        }
    }
}

fn pv(p: &mut Probe, sa: u64) -> u64 {
    let at = sa + Desc { ptr: u64::from(p.memory.ptr_size()) }.data();
    ptr_at(p, at)
}

/// Element `index` of an array of pointers.
fn element_ptr(p: &mut Probe, sa: u64, index: u64) -> u64 {
    let data = pv(p, sa);
    let ptr = u64::from(p.memory.ptr_size());
    ptr_at(p, data + index * ptr)
}

fn set_pv(p: &mut Probe, sa: u64, value: u64) {
    let at = sa + Desc { ptr: u64::from(p.memory.ptr_size()) }.data();
    put_ptr(p, at, value)
}

fn bound_at(p: &mut Probe, sa: u64) -> u64 {
    sa + Desc { ptr: u64::from(p.memory.ptr_size()) }.bounds()
}

fn features(p: &mut Probe, sa: u64) -> u16 {
    p.mem().u16(sa + 2)
}

fn set_features(p: &mut Probe, sa: u64, value: u16) {
    p.mem().put_u16(sa + 2, value)
}

fn locks(p: &mut Probe, sa: u64) -> u32 {
    u32_at(p, sa + 8)
}

/// sa1609.c's `desc`.
fn desc(p: &mut Probe, out: &mut Out, what: &str, hr: u64, sa: u64) {
    out.put(&format!("sa {what} -> {}", h(hr)));
    if sa == 0 {
        out.line(" null".into());
        return;
    }
    let ptr = u64::from(p.memory.ptr_size());
    let dims = p.mem().u16(sa);
    let feat = features(p, sa);
    let cb = u32_at(p, sa + 4);
    let lk = locks(p, sa);
    let data = pv(p, sa) != 0;
    let first = bound_at(p, sa);
    let bounds: Vec<String> = (0..u64::from(dims)).map(|i| format!("{}:{}", u32_at(p, first + 8 * i), u32_at(p, first + 8 * i + 4) as i32)).collect();
    let vt_out = alloc(p, 4);
    let vhr = call(p, "SafeArrayGetVartype", &[sa, vt_out]);
    let vt = if vhr == 0 { p.mem().u16(vt_out) } else { 0 };
    out.put(&format!(" dims={dims} feat={feat:04x} cb={cb} locks={lk} data={} bounds={} getvt={}:{vt} hidden=", u8::from(data), bounds.join(","), h(vhr)));
    let hidden = p.mem().read(sa - 16, 16);
    let record = ptr_at(p, sa - ptr);
    let text: String = if feat & 0x20 != 0 && record == REC {
        hidden[..16 - ptr as usize].iter().map(|b| format!("{b:02x}")).collect::<String>() + "<RI>"
    } else {
        hidden.iter().map(|b| format!("{b:02x}")).collect()
    };
    out.line(text);
}

fn vector(p: &mut Probe, vt: u16, lower: i32, count: u32) -> u64 {
    call(p, "SafeArrayCreateVector", &[u64::from(vt), lower as u32 as u64, u64::from(count)])
}

fn indices(p: &mut Probe, list: &[i32]) -> u64 {
    let at = alloc(p, 4 * list.len() as u32);
    for (i, &v) in list.iter().enumerate() {
        put_u32(p, at + 4 * i as u64, v as u32);
    }
    at
}

fn bound(p: &mut Probe, count: u32, lower: i32) -> u64 {
    let at = alloc(p, 8);
    put_u32(p, at, count);
    put_u32(p, at + 4, lower as u32);
    at
}

fn log(p: &mut Probe) -> String {
    format!(" log={}", p.take_log())
}

fn sa_types(p: &mut Probe, out: &mut Out) {
    let vts: [u16; 38] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 30, 31, 36, 37, 38, 64, 72, 8 | 0x4000, 3 | 0x2000, 0x7F, 0xFFF];
    let slot = alloc(p, 8);
    for vt in vts {
        let sa = vector(p, vt, 0, 2);
        desc(p, out, &format!("vector vt={vt}"), 0, sa);
        if sa != 0 {
            call(p, "SafeArrayDestroy", &[sa]);
        }
        put_ptr(p, slot, 0);
        let hr = call(p, "SafeArrayAllocDescriptorEx", &[u64::from(vt), 1, slot]);
        let sa = if hr == 0 { ptr_at(p, slot) } else { 0 };
        desc(p, out, &format!("allocex vt={vt}"), hr, sa);
        if hr == 0 {
            call(p, "SafeArrayDestroyDescriptor", &[sa]);
        }
    }
    for dims in 0..=2u64 {
        put_ptr(p, slot, 0);
        let hr = call(p, "SafeArrayAllocDescriptor", &[dims, slot]);
        let sa = if hr == 0 { ptr_at(p, slot) } else { 0 };
        desc(p, out, &format!("alloc dims={dims}"), hr, sa);
        if hr == 0 {
            put_u32(p, sa + 4, 4);
            let hr = call(p, "SafeArrayAllocData", &[sa]);
            desc(p, out, "allocdata unset bounds", hr, sa);
            call(p, "SafeArrayDestroy", &[sa]);
        }
    }
    let hr = call(p, "SafeArrayAllocDescriptorEx", &[3, 0, slot]);
    out.line(format!("sa allocex dims=0 -> {}", h(hr)));
    let hr = call(p, "SafeArrayAllocDescriptor", &[65536, slot]);
    out.line(format!("sa alloc dims=65536 -> {}", h(hr)));
    let hr = call(p, "SafeArrayAllocDescriptor", &[1, 0]);
    out.line(format!("sa alloc null out -> {}", h(hr)));
}

fn sa_bounds(p: &mut Probe, out: &mut Out) {
    let b = alloc(p, 16);
    for (i, v) in [2u32, 1, 3, 5].into_iter().enumerate() {
        put_u32(p, b + 4 * i as u64, v);
    }
    let sa = call(p, "SafeArrayCreate", &[3, 2, b]);
    desc(p, out, "create i4 [2 from 1][3 from 5]", 0, sa);
    let (dim, size) = (call(p, "SafeArrayGetDim", &[sa]), call(p, "SafeArrayGetElemsize", &[sa]));
    out.line(format!("sa dim={dim} elemsize={size}"));
    let (l, u) = (alloc(p, 4), alloc(p, 4));
    for i in 0..=3u64 {
        put_u32(p, l, 12345);
        put_u32(p, u, 12345);
        let hr = call(p, "SafeArrayGetLBound", &[sa, i, l]);
        let lv = u32_at(p, l) as i32;
        let hr2 = call(p, "SafeArrayGetUBound", &[sa, i, u]);
        let uv = u32_at(p, u) as i32;
        out.line(format!("sa lbound {i} -> {} {lv} ubound -> {} {uv}", h(hr), h(hr2)));
    }
    let slot = alloc(p, 8);
    for (k, ix) in [[1, 5], [2, 5], [1, 6], [2, 7], [3, 5], [0, 5], [1, 8], [1, 4]].into_iter().enumerate() {
        let idx = indices(p, &ix);
        put_ptr(p, slot, 0);
        let hr = call(p, "SafeArrayPtrOfIndex", &[sa, idx, slot]);
        let off = if hr == 0 { (ptr_at(p, slot) - pv(p, sa)) as i64 } else { -1 };
        out.line(format!("sa ptrofindex {},{} -> {} off={off}", ix[0], ix[1], h(hr)));
        let value = alloc(p, 4);
        put_u32(p, value, 100 + k as u32);
        let hr = call(p, "SafeArrayPutElement", &[sa, idx, value]);
        out.line(format!("sa put {},{} -> {}", ix[0], ix[1], h(hr)));
    }
    let data = pv(p, sa);
    let values: Vec<String> = (0..6).map(|k| (u32_at(p, data + 4 * k) as i32).to_string()).collect();
    out.line(format!("sa data {}", values.join(",")));
    let idx = indices(p, &[2, 7]);
    put_u32(p, l, 0);
    let hr = call(p, "SafeArrayGetElement", &[sa, idx, l]);
    let lv = u32_at(p, l);
    out.line(format!("sa get 2,7 -> {} {lv}", h(hr)));
    let hr = call(p, "SafeArrayGetElement", &[sa, 0, l]);
    out.line(format!("sa get null index -> {}", h(hr)));
    let nb = bound(p, 4, 0);
    let hr = call(p, "SafeArrayRedim", &[sa, nb]);
    desc(p, out, "redim [4 from 0]", hr, sa);
    let data = pv(p, sa);
    let values: Vec<String> = (0..8).map(|k| (u32_at(p, data + 4 * k) as i32).to_string()).collect();
    out.line(format!("sa data {}", values.join(",")));
    call(p, "SafeArrayDestroy", &[sa]);
    let (dim, size) = (call(p, "SafeArrayGetDim", &[0]), call(p, "SafeArrayGetElemsize", &[0]));
    out.line(format!("sa getdim null={dim} elemsize null={size}"));
    let hr = call(p, "SafeArrayGetLBound", &[0, 1, l]);
    out.line(format!("sa lbound null -> {}", h(hr)));
    for (label, name) in [("destroy", "SafeArrayDestroy"), ("destroydata", "SafeArrayDestroyData"), ("destroydesc", "SafeArrayDestroyDescriptor"), ("lock", "SafeArrayLock"), ("unlock", "SafeArrayUnlock")] {
        let hr = call(p, name, &[0]);
        out.line(format!("sa {label} null -> {}", h(hr)));
    }
    put_ptr(p, slot, 1);
    let hr = call(p, "SafeArrayAccessData", &[0, slot]);
    out.line(format!("sa accessdata null -> {}", h(hr)));
    put_ptr(p, slot, 1);
    let hr = call(p, "SafeArrayCopy", &[0, slot]);
    let copied = ptr_at(p, slot);
    out.line(format!("sa copy null -> {} out={}", h(hr), u8::from(copied != 0)));
}

fn sa_locks(p: &mut Probe, out: &mut Out) {
    let sa = vector(p, 3, 0, 3);
    let nb = bound(p, 5, 0);
    let data = pv(p, sa);
    for i in 0..3 {
        put_u32(p, data + 4 * i, i as u32 + 1);
    }
    let locks_line = |p: &mut Probe, out: &mut Out, label: &str, name: &str, args: &[u64]| {
        let hr = call(p, name, args);
        let n = locks(p, sa);
        out.line(format!("sa {label} -> {} locks={n}", h(hr)));
    };
    locks_line(p, out, "lock", "SafeArrayLock", &[sa]);
    locks_line(p, out, "lock", "SafeArrayLock", &[sa]);
    locks_line(p, out, "destroy locked", "SafeArrayDestroy", &[sa]);
    locks_line(p, out, "destroydata locked", "SafeArrayDestroyData", &[sa]);
    locks_line(p, out, "destroydesc locked", "SafeArrayDestroyDescriptor", &[sa]);
    locks_line(p, out, "redim locked", "SafeArrayRedim", &[sa, nb]);
    let first = bound_at(p, sa);
    let (data_set, elements) = (pv(p, sa) != 0, u32_at(p, first));
    out.line(format!("sa locked data={} bounds={elements}", u8::from(data_set)));
    locks_line(p, out, "unlock", "SafeArrayUnlock", &[sa]);
    locks_line(p, out, "unlock", "SafeArrayUnlock", &[sa]);
    locks_line(p, out, "unlock", "SafeArrayUnlock", &[sa]);
    let slot = alloc(p, 8);
    let hr = call(p, "SafeArrayAccessData", &[sa, slot]);
    let same = ptr_at(p, slot) == pv(p, sa);
    let n = locks(p, sa);
    out.line(format!("sa accessdata -> {} same={} locks={n}", h(hr), u8::from(same)));
    locks_line(p, out, "unaccessdata", "SafeArrayUnaccessData", &[sa]);
    locks_line(p, out, "unaccessdata", "SafeArrayUnaccessData", &[sa]);
    let hr = call(p, "SafeArrayRedim", &[sa, nb]);
    desc(p, out, "redim vector 3 to 5", hr, sa);
    let data = pv(p, sa);
    let values: Vec<String> = (0..5).map(|k| (u32_at(p, data + 4 * k) as i32).to_string()).collect();
    out.line(format!("sa data {}", values.join(",")));
    put_u32(p, nb, 2);
    put_u32(p, nb + 4, 7);
    let hr = call(p, "SafeArrayRedim", &[sa, nb]);
    desc(p, out, "redim to [2 from 7]", hr, sa);
    put_u32(p, nb, 0);
    put_u32(p, nb + 4, 0);
    let hr = call(p, "SafeArrayRedim", &[sa, nb]);
    desc(p, out, "redim to 0", hr, sa);
    let hr = call(p, "SafeArrayDestroy", &[sa]);
    out.line(format!("sa destroy -> {}", h(hr)));
    // A static array's data is the caller's.
    let mine = alloc(p, 16);
    for (i, v) in [9u32, 8, 7, 6].into_iter().enumerate() {
        put_u32(p, mine + 4 * i as u64, v);
    }
    call(p, "SafeArrayAllocDescriptor", &[1, slot]);
    let st = ptr_at(p, slot);
    let f = features(p, st);
    set_features(p, st, f | 0x2);
    put_u32(p, st + 4, 4);
    let first = bound_at(p, st);
    put_u32(p, first, 4);
    set_pv(p, st, mine);
    put_u32(p, nb, 2);
    let hr = call(p, "SafeArrayRedim", &[st, nb]);
    out.line(format!("sa redim static -> {}", h(hr)));
    let hr = call(p, "SafeArrayDestroyData", &[st]);
    let (kept_data, first_value) = (pv(p, st) != 0, u32_at(p, mine));
    out.line(format!("sa destroydata static -> {} data={} mine={first_value}", h(hr), u8::from(kept_data)));
    let hr = call(p, "SafeArrayDestroy", &[st]);
    out.line(format!("sa destroy static -> {}", h(hr)));
    let fx = vector(p, 3, 0, 2);
    let f = features(p, fx);
    set_features(p, fx, f | 0x10);
    put_u32(p, nb, 3);
    let hr = call(p, "SafeArrayRedim", &[fx, nb]);
    out.line(format!("sa redim fixedsize -> {}", h(hr)));
    set_features(p, fx, f);
    call(p, "SafeArrayDestroy", &[fx]);
}

fn sa_elements(p: &mut Probe, out: &mut Out) {
    let ptr = u64::from(p.memory.ptr_size());
    let sa = vector(p, 8, 0, 2);
    let slot = alloc(p, 8);
    let i0 = indices(p, &[0]);
    let input = bstr(p, "ab");
    let hr = call(p, "SafeArrayPutElement", &[sa, i0, input]);
    let stored = element_ptr(p, sa, 0);
    let len = u32_at(p, stored - 4) / 2;
    out.line(format!("sa bstr put -> {} copied={} len={len}", h(hr), u8::from(stored != input)));
    let hr = call(p, "SafeArrayGetElement", &[sa, i0, slot]);
    let got = ptr_at(p, slot);
    let text = put_bstr(p, got);
    out.line(format!("sa bstr get -> {} copied={} {text}", h(hr), u8::from(got != stored)));
    p.mem().free_bstr(got);
    let i1 = indices(p, &[1]);
    let hr = call(p, "SafeArrayPutElement", &[sa, i1, 0]);
    let second = element_ptr(p, sa, 1);
    out.line(format!("sa bstr put null -> {} stored={}", h(hr), u8::from(second != 0)));
    put_ptr(p, slot, 1);
    let hr = call(p, "SafeArrayGetElement", &[sa, i1, slot]);
    let got = ptr_at(p, slot);
    out.line(format!("sa bstr get null -> {} got={}", h(hr), u8::from(got != 0)));
    let i2 = indices(p, &[2]);
    let hr = call(p, "SafeArrayPutElement", &[sa, i2, input]);
    out.line(format!("sa bstr put past end -> {}", h(hr)));
    let im1 = indices(p, &[-1]);
    let hr = call(p, "SafeArrayPutElement", &[sa, im1, input]);
    out.line(format!("sa bstr put before -> {}", h(hr)));
    let hr = call(p, "SafeArrayCopy", &[sa, slot]);
    let copy = ptr_at(p, slot);
    desc(p, out, "copy bstr vector", hr, copy);
    let deep = element_ptr(p, copy, 0) != element_ptr(p, sa, 0);
    out.line(format!("sa copy bstr deep={}", u8::from(deep)));
    let same = vector(p, 8, 0, 2);
    let other = vector(p, 8, 0, 3);
    let hr = call(p, "SafeArrayCopyData", &[sa, same]);
    let first_same = element_ptr(p, same, 0);
    let deep = first_same != element_ptr(p, sa, 0);
    let text = put_bstr(p, first_same);
    out.line(format!("sa copydata -> {} deep={} {text}", h(hr), u8::from(deep)));
    let hr = call(p, "SafeArrayCopyData", &[sa, other]);
    out.line(format!("sa copydata other shape -> {}", h(hr)));
    call(p, "SafeArrayDestroy", &[same]);
    call(p, "SafeArrayDestroy", &[other]);
    call(p, "SafeArrayDestroy", &[copy]);
    call(p, "SafeArrayDestroy", &[sa]);
    p.mem().free_bstr(input);

    // Interfaces are counted.
    let sa = vector(p, 13, 0, 2);
    p.unk_refs = 1;
    let hr = call(p, "SafeArrayPutElement", &[sa, i0, UNK]);
    let l = log(p);
    out.line(format!("sa unk put -> {} refs={}{l}", h(hr), p.unk_refs));
    let hr = call(p, "SafeArrayGetElement", &[sa, i0, slot]);
    let u = ptr_at(p, slot);
    let l = log(p);
    out.line(format!("sa unk get -> {} same={} refs={}{l}", h(hr), u8::from(u == UNK), p.unk_refs));
    p.mem().release(u);
    p.take_log();
    let hr = call(p, "SafeArrayCopy", &[sa, slot]);
    let copy = ptr_at(p, slot);
    let l = log(p);
    out.line(format!("sa unk copy -> {} refs={}{l}", h(hr), p.unk_refs));
    let hr = call(p, "SafeArrayDestroy", &[copy]);
    let l = log(p);
    out.line(format!("sa unk destroy -> {} refs={}{l}", h(hr), p.unk_refs));
    let hr = call(p, "SafeArrayDestroyData", &[sa]);
    let data = pv(p, sa) != 0;
    let l = log(p);
    out.line(format!("sa unk destroydata -> {} refs={} data={}{l}", h(hr), p.unk_refs, u8::from(data)));
    call(p, "SafeArrayDestroy", &[sa]);

    // VARIANTs.
    let size = variant_size(ptr as u32);
    let sa = vector(p, 12, 0, 2);
    let (v, w) = (alloc(p, size), alloc(p, size));
    let xy = bstr(p, "xy");
    p.mem().put_u16(v, VT_BSTR);
    put_ptr(p, v + 8, xy);
    let hr = call(p, "SafeArrayPutElement", &[sa, i1, v]);
    let element = pv(p, sa) + u64::from(size);
    let deep = ptr_at(p, element + 8) != xy;
    out.line(format!("sa variant put -> {} deep={}", h(hr), u8::from(deep)));
    let hr = call(p, "SafeArrayGetElement", &[sa, i1, w]);
    let text = put_value(p, w);
    out.line(format!("sa variant get -> {} {text}", h(hr)));
    call(p, "VariantClear", &[w]);
    call(p, "VariantClear", &[v]);
    p.mem().put_u16(v, 0x7F);
    let hr = call(p, "SafeArrayPutElement", &[sa, i1, v]);
    out.line(format!("sa variant put bad -> {}", h(hr)));
    call(p, "SafeArrayDestroy", &[sa]);

    // SetIID and GetIID.
    let g = alloc(p, 16);
    let mine = mine(p, 0x1609_0001);
    let sa = vector(p, 9, 0, 1);
    p.mem().write(g, &[0xAA; 16]);
    let hr = call(p, "SafeArrayGetIID", &[sa, g]);
    let text = guid(p, g);
    out.line(format!("sa getiid dispatch -> {} {text}", h(hr)));
    let hr = call(p, "SafeArraySetIID", &[sa, mine]);
    out.line(format!("sa setiid -> {}", h(hr)));
    let hr = call(p, "SafeArrayGetIID", &[sa, g]);
    let text = guid(p, g);
    out.line(format!("sa getiid -> {} {text}", h(hr)));
    desc(p, out, "dispatch with iid", 0, sa);
    call(p, "SafeArrayDestroy", &[sa]);
    let sa = vector(p, 3, 0, 1);
    for (label, name, arg) in [("getiid i4", "SafeArrayGetIID", g), ("setiid i4", "SafeArraySetIID", mine), ("getrecordinfo i4", "SafeArrayGetRecordInfo", g), ("setrecordinfo i4", "SafeArraySetRecordInfo", REC)] {
        let hr = call(p, name, &[sa, arg]);
        out.line(format!("sa {label} -> {}", h(hr)));
    }
    call(p, "SafeArrayDestroy", &[sa]);
    let sa = vector(p, 13, 0, 1);
    let hr = call(p, "SafeArrayGetIID", &[sa, g]);
    let text = guid(p, g);
    out.line(format!("sa getiid unknown -> {} {text}", h(hr)));
    call(p, "SafeArrayDestroy", &[sa]);
    let one = bound(p, 1, 0);
    let sa = call(p, "SafeArrayCreateEx", &[9, 1, one, mine]);
    let hr = call(p, "SafeArrayGetIID", &[sa, g]);
    let text = guid(p, g);
    out.line(format!("sa createex dispatch iid -> {} {text}", h(hr)));
    call(p, "SafeArrayDestroy", &[sa]);
    let sa = call(p, "SafeArrayCreateVectorEx", &[13, 0, 1, mine]);
    let hr = call(p, "SafeArrayGetIID", &[sa, g]);
    let text = guid(p, g);
    out.line(format!("sa createvectorex unknown iid -> {} {text}", h(hr)));
    call(p, "SafeArrayDestroy", &[sa]);
}

fn sa_records(p: &mut Probe, out: &mut Out) {
    p.take_log();
    let slot = alloc(p, 8);
    let sa = call(p, "SafeArrayCreateVectorEx", &[36, 0, 2, REC]);
    desc(p, out, "createvectorex record", 0, sa);
    let l = log(p);
    out.line(format!("sa record refs={}{l}", p.rec_refs));
    let data = pv(p, sa);
    let first = p.mem().read(data, 1)[0];
    out.line(format!("sa record first bytes {first:02x}"));
    let hr = call(p, "SafeArrayGetRecordInfo", &[sa, slot]);
    let ri = ptr_at(p, slot);
    let l = log(p);
    out.line(format!("sa getrecordinfo -> {} same={} refs={}{l}", h(hr), u8::from(ri == REC), p.rec_refs));
    p.mem().release(ri);
    p.take_log();
    let (buf, got) = (alloc(p, 12), alloc(p, 12));
    p.mem().write(buf, &[0x22; 12]);
    let i1 = indices(p, &[1]);
    let hr = call(p, "SafeArrayPutElement", &[sa, i1, buf]);
    let data = pv(p, sa);
    let byte = p.mem().read(data + 12, 1)[0];
    let l = log(p);
    out.line(format!("sa record put -> {} byte={byte:02x}{l}", h(hr)));
    let hr = call(p, "SafeArrayGetElement", &[sa, i1, got]);
    let byte = p.mem().read(got, 1)[0];
    let l = log(p);
    out.line(format!("sa record get -> {} byte={byte:02x}{l}", h(hr)));
    let hr = call(p, "SafeArrayCopy", &[sa, slot]);
    let copy = ptr_at(p, slot);
    desc(p, out, "copy record", hr, copy);
    let l = log(p);
    out.line(format!("sa record copy refs={}{l}", p.rec_refs));
    let hr = call(p, "SafeArrayDestroy", &[copy]);
    let l = log(p);
    out.line(format!("sa record destroy copy -> {} refs={}{l}", h(hr), p.rec_refs));
    let nb = bound(p, 3, 0);
    let hr = call(p, "SafeArrayRedim", &[sa, nb]);
    let l = log(p);
    out.line(format!("sa record redim 3 -> {}{l}", h(hr)));
    put_u32(p, nb, 1);
    let hr = call(p, "SafeArrayRedim", &[sa, nb]);
    let l = log(p);
    out.line(format!("sa record redim 1 -> {}{l}", h(hr)));
    let hr = call(p, "SafeArrayDestroy", &[sa]);
    let l = log(p);
    out.line(format!("sa record destroy -> {} refs={}{l}", h(hr), p.rec_refs));
    put_ptr(p, slot, 0);
    let hr = call(p, "SafeArrayAllocDescriptorEx", &[36, 1, slot]);
    let sa = ptr_at(p, slot);
    desc(p, out, "allocex record", hr, sa);
    let hr = call(p, "SafeArraySetRecordInfo", &[sa, REC]);
    let l = log(p);
    out.line(format!("sa setrecordinfo -> {} refs={}{l}", h(hr), p.rec_refs));
    desc(p, out, "allocex record with info", hr, sa);
    let hr = call(p, "SafeArraySetRecordInfo", &[sa, 0]);
    let l = log(p);
    out.line(format!("sa setrecordinfo null -> {} refs={}{l}", h(hr), p.rec_refs));
    let hr = call(p, "SafeArrayDestroyDescriptor", &[sa]);
    let l = log(p);
    out.line(format!("sa destroydesc -> {}{l}", h(hr)));
    let made = call(p, "SafeArrayCreateVector", &[36, 0, 1]);
    out.line(format!("sa createvector record -> {}", u8::from(made != 0)));
    let made = call(p, "SafeArrayCreateVectorEx", &[36, 0, 1, 0]);
    out.line(format!("sa createvectorex record null -> {}", u8::from(made != 0)));
    put_ptr(p, slot, 1);
    let hr = call(p, "GetRecordInfoFromTypeInfo", &[0, slot]);
    out.line(format!("sa getrecordinfofromtypeinfo null -> {}", h(hr)));
    let lib = mine(p, 0x1609_0002);
    let hr = call(p, "GetRecordInfoFromGuids", &[lib, 1, 0, 0x409, lib, slot]);
    out.line(format!("sa getrecordinfofromguids unregistered -> {}", h(hr)));
}

/// Round r3's SAFEARRAY line: a NULL BSTR element is read as "".
fn sa_null_element(p: &mut Probe, out: &mut Out) {
    let sa = vector(p, 8, 0, 1);
    let (at, slot) = (indices(p, &[0]), alloc(p, 8));
    put_ptr(p, slot, 1);
    let hr = call(p, "SafeArrayGetElement", &[sa, at, slot]);
    let got = ptr_at(p, slot);
    let text = if got == 1 { "untouched".to_string() } else { put_bstr(p, got) };
    out.line(format!("sa bstr get null element -> {} {text}", h(hr)));
    call(p, "SafeArrayDestroy", &[sa]);
}

fn safe_arrays(ptr: u32) {
    let ctx = context(ptr);
    let mut p = Probe::new(&ctx, ptr);
    let mut out = Out::new();
    sa_types(&mut p, &mut out);
    sa_bounds(&mut p, &mut out);
    sa_locks(&mut p, &mut out);
    sa_elements(&mut p, &mut out);
    sa_records(&mut p, &mut out);
    sa_null_element(&mut p, &mut out);
    compare("sa ", ptr, &out.0);
}

#[test]
fn safe_arrays_behave_as_on_windows_32() {
    safe_arrays(4);
}

#[test]
fn safe_arrays_behave_as_on_windows_64() {
    safe_arrays(8);
}

/// Method `slot` of an object, called as the program calls it.
fn method(p: &mut Probe, object: u64, slot: u64, args: &[u64]) -> u64 {
    p.mem().call_method(object, slot, args)
}

const QI: u64 = 0;
const ADD_REF: u64 = 1;
const RELEASE: u64 = 2;

fn iid(p: &mut Probe, bytes: [u8; 16]) -> u64 {
    let at = alloc(p, 16);
    p.mem().write(at, &bytes);
    at
}

fn error_info(ptr: u32) {
    let ctx = context(ptr);
    let mut p = Probe::new(&ctx, ptr);
    let p = &mut p;
    let mut out = Out::new();
    let (cei_slot, ei_slot, unk_slot, other) = (alloc(p, 8), alloc(p, 8), alloc(p, 8), alloc(p, 8));
    let hr = call(p, "CreateErrorInfo", &[cei_slot]);
    let cei = ptr_at(p, cei_slot);
    out.line(format!("ei create -> {} obj={}", h(hr), u8::from(cei != 0)));
    let iid_errorinfo = iid(p, [0x20, 0xB1, 0xF2, 0x1C, 0x7D, 0x54, 0x1B, 0x10, 0x8E, 0x65, 0x08, 0x00, 0x2B, 0x2B, 0xD1, 0x19]);
    let iid_create = iid(p, [0x40, 0x33, 0xF0, 0x22, 0x7D, 0x54, 0x1B, 0x10, 0x8E, 0x65, 0x08, 0x00, 0x2B, 0x2B, 0xD1, 0x19]);
    let iid_unknown = iid(p, [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    let iid_support = iid(p, [0x60, 0x3D, 0x0B, 0xDF, 0x8F, 0x54, 0x1B, 0x10, 0x8E, 0x65, 0x08, 0x00, 0x2B, 0x2B, 0xD1, 0x19]);
    let hr = method(p, cei, QI, &[iid_errorinfo, ei_slot]);
    let ei = ptr_at(p, ei_slot);
    out.line(format!("ei qi errorinfo -> {} other={}", h(hr), u8::from(ei != cei)));
    let hr = method(p, cei, QI, &[iid_unknown, unk_slot]);
    let unk = ptr_at(p, unk_slot);
    out.line(format!("ei qi unknown -> {} same_as_create={}", h(hr), u8::from(unk == cei)));
    let hr = method(p, cei, QI, &[iid_support, other]);
    out.line(format!("ei qi supporterrorinfo -> {}", h(hr)));
    let hr = method(p, ei, QI, &[iid_create, other]);
    let back = ptr_at(p, other);
    out.line(format!("ei qi back -> {} same={}", h(hr), u8::from(back == cei)));
    if back != 0 {
        method(p, back, RELEASE, &[]);
    }
    let up = method(p, ei, ADD_REF, &[]);
    let down = method(p, ei, RELEASE, &[]);
    out.line(format!("ei addref={up} release={down}"));
    method(p, unk, RELEASE, &[]);
    // IErrorInfo: GetGUID 3, GetSource 4, GetDescription 5, GetHelpFile 6,
    // GetHelpContext 7; ICreateErrorInfo: SetGUID 3 ... SetHelpContext 7.
    let b = alloc(p, 8);
    put_ptr(p, b, 1);
    let hr = method(p, ei, 5, &[b]);
    let value = ptr_at(p, b);
    let text = if value == 1 { "untouched".to_string() } else { put_bstr(p, value) };
    out.line(format!("ei description unset -> {} {text}", h(hr)));
    put_ptr(p, b, 1);
    let hr = method(p, ei, 4, &[b]);
    let value = ptr_at(p, b);
    out.line(format!("ei source unset -> {} {}", h(hr), if value == 0 { "null" } else { "set" }));
    let c = alloc(p, 4);
    put_u32(p, c, 7);
    let hr = method(p, ei, 7, &[c]);
    let context_value = u32_at(p, c);
    out.line(format!("ei helpcontext unset -> {} {context_value}", h(hr)));
    let g = alloc(p, 16);
    p.mem().write(g, &[0xAA; 16]);
    let hr = method(p, ei, 3, &[g]);
    let text = guid(p, g);
    out.line(format!("ei guid unset -> {} {text}", h(hr)));
    let hr = method(p, cei, 5, &[0]);
    out.line(format!("ei setdescription null -> {}", h(hr)));
    put_ptr(p, b, 1);
    let hr = method(p, ei, 5, &[b]);
    let value = ptr_at(p, b);
    out.line(format!("ei description null -> {} {}", h(hr), if value == 0 { "null" } else { "set" }));
    let wide = |p: &mut Probe, text: &str| {
        let at = alloc(p, 2 * text.len() as u32 + 2);
        let bytes: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        p.mem().write(at, &bytes);
        at
    };
    let mine = mine(p, 0x1609_0003);
    let (src, dsc, hlp) = (wide(p, "src"), wide(p, "desc"), wide(p, "h.hlp"));
    let set = [method(p, cei, 3, &[mine]), method(p, cei, 4, &[src]), method(p, cei, 5, &[dsc]), method(p, cei, 6, &[hlp]), method(p, cei, 7, &[42])];
    out.line(format!("ei set -> {}", set.iter().map(|&v| h(v)).collect::<Vec<_>>().join(" ")));
    let mut line = String::new();
    for (label, slot) in [("description", 5), (" source", 4), (" helpfile", 6)] {
        let hr = method(p, ei, slot, &[b]);
        let value = ptr_at(p, b);
        let text = put_bstr(p, value);
        p.mem().free_bstr(value);
        line.push_str(&format!("{label} -> {} {text}", h(hr)));
    }
    let hr = method(p, ei, 7, &[c]);
    let context_value = u32_at(p, c);
    method(p, ei, 3, &[g]);
    let text = guid(p, g);
    out.line(format!("ei {line} helpcontext -> {} {context_value} guid -> {text}", h(hr)));
    let empty = wide(p, "");
    let hr = method(p, cei, 5, &[empty]);
    out.line(format!("ei setdescription empty -> {}", h(hr)));
    let hr = method(p, ei, 5, &[b]);
    let value = ptr_at(p, b);
    let text = put_bstr(p, value);
    out.line(format!("ei description empty -> {} {text}", h(hr)));
    p.mem().free_bstr(value);
    let hr = method(p, ei, 5, &[0]);
    out.line(format!("ei getdescription null -> {}", h(hr)));

    method(p, ei, ADD_REF, &[]);
    let refs = method(p, ei, RELEASE, &[]);
    out.line(format!("ei refs before set={refs}"));
    let hr = call(p, "SetErrorInfo", &[0, ei]);
    method(p, ei, ADD_REF, &[]);
    let refs = method(p, ei, RELEASE, &[]);
    out.line(format!("ei seterrorinfo -> {} refs={refs}", h(hr)));
    // The probe's second thread.
    let got = alloc(p, 8);
    p.thread = 2;
    put_ptr(p, got, 1);
    let hr = call(p, "GetErrorInfo", &[0, got]);
    let value = ptr_at(p, got);
    out.line(format!("ei other thread get -> {} got={}", h(hr), u8::from(value != 0)));
    p.thread = 1;
    let hr = call(p, "GetErrorInfo", &[0, got]);
    let value = ptr_at(p, got);
    method(p, ei, ADD_REF, &[]);
    let refs = method(p, ei, RELEASE, &[]);
    out.line(format!("ei geterrorinfo -> {} same={} refs={refs}", h(hr), u8::from(value == ei)));
    if value != 0 {
        method(p, value, RELEASE, &[]);
    }
    put_ptr(p, got, 1);
    let hr = call(p, "GetErrorInfo", &[0, got]);
    let value = ptr_at(p, got);
    out.line(format!("ei geterrorinfo again -> {} got={}", h(hr), u8::from(value != 0)));
    let hr = call(p, "GetErrorInfo", &[1, got]);
    out.line(format!("ei geterrorinfo reserved -> {}", h(hr)));
    let hr = call(p, "GetErrorInfo", &[0, 0]);
    out.line(format!("ei geterrorinfo null -> {}", h(hr)));
    let hr = call(p, "SetErrorInfo", &[1, ei]);
    out.line(format!("ei seterrorinfo reserved -> {}", h(hr)));
    call(p, "SetErrorInfo", &[0, ei]);
    let hr = call(p, "SetErrorInfo", &[0, 0]);
    out.line(format!("ei seterrorinfo null -> {}", h(hr)));
    put_ptr(p, got, 1);
    let hr = call(p, "GetErrorInfo", &[0, got]);
    let value = ptr_at(p, got);
    out.line(format!("ei after clear -> {} got={}", h(hr), u8::from(value != 0)));
    p.unk_refs = 1;
    let hr = call(p, "SetErrorInfo", &[0, UNK]);
    out.line(format!("ei set foreign -> {} refs={}", h(hr), p.unk_refs));
    let hr = call(p, "GetErrorInfo", &[0, got]);
    let value = ptr_at(p, got);
    out.line(format!("ei get foreign -> {} same={} refs={}", h(hr), u8::from(value == UNK), p.unk_refs));
    p.take_log();
    let released = method(p, ei, RELEASE, &[]);
    let last = method(p, cei, RELEASE, &[]);
    out.line(format!("ei release={released} last={last}"));
    let hr = call(p, "CreateErrorInfo", &[0]);
    out.line(format!("ei create null -> {}", h(hr)));
    compare("ei ", ptr, &out.0);
    assert!(ctx.shared.borrow().ext.find::<super::errorinfo::State>().unwrap().objects.is_empty(), "the object is gone");
}

#[test]
fn error_objects_behave_as_on_windows_32() {
    error_info(4);
}

#[test]
fn error_objects_behave_as_on_windows_64() {
    error_info(8);
}

fn copies(ptr: u32) {
    let ctx = context(ptr);
    let mut p = Probe::new(&ctx, ptr);
    let p = &mut p;
    let mut out = Out::new();
    let size = variant_size(ptr);
    let (a, b, c) = (alloc(p, size), alloc(p, size), alloc(p, size));
    let l = alloc(p, 4);
    put_u32(p, l, 41);
    let s_slot = alloc(p, 8);
    let s = bstr(p, "ref");
    put_ptr(p, s_slot, s);
    let set = |p: &mut Probe, at: u64, vt: u16, value: u64| {
        p.mem().put_u16(at, vt);
        p.mem().put_ptr(at + 8, value);
    };
    let ab = bstr(p, "ab");
    set(p, a, VT_BSTR, ab);
    let hr = call(p, "VariantCopy", &[b, a]);
    let deep = ptr_at(p, b + 8) != ptr_at(p, a + 8);
    let text = put_value(p, b);
    out.line(format!("vc copy bstr -> {} deep={} {text}", h(hr), u8::from(deep)));
    set(p, c, VT_I4, 3);
    let hr = call(p, "VariantCopy", &[b, c]);
    let text = put_value(p, b);
    out.line(format!("vc copy over bstr -> {} {text}", h(hr)));
    p.mem().put_u16(c, 0x7F);
    let hr = call(p, "VariantCopy", &[b, c]);
    let vt = p.mem().u16(b);
    out.line(format!("vc copy bad -> {} vt={vt}", h(hr)));
    set(p, c, VT_BSTR | VT_BYREF, s_slot);
    let hr = call(p, "VariantCopy", &[b, c]);
    let (vt, same) = (p.mem().u16(b), ptr_at(p, b + 8) == s_slot);
    out.line(format!("vc copy byref -> {} vt={vt:04x} same={}", h(hr), u8::from(same)));
    let hr = call(p, "VariantCopyInd", &[b, c]);
    let text = put_value(p, b);
    let deep = ptr_at(p, b + 8) != s;
    out.line(format!("vc copyind bstr -> {} {text} deep={}", h(hr), u8::from(deep)));
    call(p, "VariantClear", &[b]);
    set(p, c, VT_I4 | VT_BYREF, l);
    let hr = call(p, "VariantCopyInd", &[b, c]);
    let text = put_value(p, b);
    out.line(format!("vc copyind i4 -> {} {text}", h(hr)));
    let (inner, deeper) = (alloc(p, size), alloc(p, size));
    p.mem().put_u16(inner, VT_R8);
    p.mem().write(inner + 8, &1.5f64.to_bits().to_le_bytes());
    set(p, c, VT_VARIANT | VT_BYREF, inner);
    let hr = call(p, "VariantCopyInd", &[b, c]);
    let text = put_value(p, b);
    out.line(format!("vc copyind variant -> {} {text}", h(hr)));
    set(p, deeper, VT_I4 | VT_BYREF, l);
    put_ptr(p, c + 8, deeper);
    let hr = call(p, "VariantCopyInd", &[b, c]);
    let vt = p.mem().u16(b);
    out.line(format!("vc copyind variant of byref -> {} vt={vt:04x}", h(hr)));
    set(p, inner, VT_VARIANT | VT_BYREF, deeper);
    put_ptr(p, c + 8, inner);
    let hr = call(p, "VariantCopyInd", &[b, c]);
    let vt = p.mem().u16(b);
    out.line(format!("vc copyind variant of variant -> {} vt={vt:04x}", h(hr)));
    p.mem().put_u16(b, VT_EMPTY);
    let hr = call(p, "VariantCopyInd", &[b, a]);
    let text = put_value(p, b);
    out.line(format!("vc copyind plain -> {} {text}", h(hr)));
    call(p, "VariantClear", &[b]);
    p.mem().put_u16(c, 0x7F | VT_BYREF);
    let hr = call(p, "VariantCopyInd", &[b, c]);
    out.line(format!("vc copyind bad -> {}", h(hr)));
    let hr = call(p, "VariantCopyInd", &[a, a]);
    let text = put_value(p, a);
    out.line(format!("vc copyind self -> {} {text}", h(hr)));
    p.mem().put_u16(c, 0x7F);
    let hr = call(p, "VariantClear", &[c]);
    let vt = p.mem().u16(c);
    out.line(format!("vc clear bad -> {} vt={vt}", h(hr)));
    set(p, c, VT_I4 | VT_BYREF, l);
    let hr = call(p, "VariantClear", &[c]);
    let (vt, lv) = (p.mem().u16(c), u32_at(p, l));
    out.line(format!("vc clear byref -> {} vt={vt} l={lv}", h(hr)));
    let array = vector(p, 3, 0, 1);
    set(p, c, VT_I4 | VT_ARRAY, array);
    let hr = call(p, "VariantClear", &[c]);
    let vt = p.mem().u16(c);
    out.line(format!("vc clear array -> {} vt={vt}", h(hr)));
    let array = vector(p, 3, 0, 1);
    set(p, c, VT_I4 | VT_ARRAY, array);
    call(p, "SafeArrayLock", &[array]);
    let hr = call(p, "VariantClear", &[c]);
    let vt = p.mem().u16(c);
    out.line(format!("vc clear locked array -> {} vt={vt}", h(hr)));
    p.unk_refs = 1;
    set(p, c, VT_UNKNOWN, UNK);
    let hr = call(p, "VariantClear", &[c]);
    out.line(format!("vc clear unknown -> {} refs={}", h(hr), p.unk_refs));
    p.unk_refs = 1;
    set(p, c, VT_UNKNOWN, UNK);
    let hr = call(p, "VariantCopy", &[b, c]);
    out.line(format!("vc copy unknown -> {} refs={}", h(hr), p.unk_refs));
    call(p, "VariantClear", &[b]);
    let array = vector(p, 3, 0, 2);
    let data = pv(p, array);
    put_u32(p, data + 4, 5);
    set(p, c, VT_I4 | VT_ARRAY, array);
    let hr = call(p, "VariantCopy", &[b, c]);
    let copied = ptr_at(p, b + 8);
    let data = pv(p, copied);
    let v = u32_at(p, data + 4);
    out.line(format!("vc copy array -> {} deep={} v={v}", h(hr), u8::from(copied != array)));
    call(p, "VariantClear", &[b]);
    call(p, "SafeArrayDestroy", &[array]);
    p.take_log();
    let seventy_seven = bstr(p, "77");
    set(p, a, VT_BSTR, seventy_seven);
    let hr = call(p, "VariantChangeType", &[a, a, 0, u64::from(VT_I4)]);
    let text = put_value(p, a);
    out.line(format!("vc change in place -> {} {text}", h(hr)));
    set(p, c, VT_I4 | VT_BYREF, l);
    let hr = call(p, "VariantChangeType", &[b, c, 0, u64::from(VT_BSTR)]);
    let text = if hr & 0x8000_0000 == 0 { put_value(p, b) } else { "-".into() };
    out.line(format!("vc change byref -> {} {text}", h(hr)));
    call(p, "VariantClear", &[b]);
    set(p, c, VT_I4, 5);
    let hr = call(p, "VariantChangeType", &[b, c, 0, u64::from(VT_I4 | VT_BYREF)]);
    out.line(format!("vc change to byref -> {}", h(hr)));
    set(p, c, VT_UNKNOWN, UNK);
    let hr = call(p, "VariantChangeType", &[b, c, 0, u64::from(VT_I4)]);
    out.line(format!("vc change unknown to i4 -> {}", h(hr)));
    set(p, c, VT_I4, 5);
    let hr = call(p, "VariantChangeType", &[b, c, 0, u64::from(VT_UNKNOWN)]);
    out.line(format!("vc change i4 to unknown -> {}", h(hr)));
    let hr = call(p, "VariantChangeType", &[0, c, 0, u64::from(VT_I4)]);
    out.line(format!("vc change null args -> {}", h(hr)));
    compare("vc ", ptr, &out.0);
}

#[test]
fn variant_copies_and_clears_behave_as_on_windows_32() {
    copies(4);
}

#[test]
fn variant_copies_and_clears_behave_as_on_windows_64() {
    copies(8);
}
