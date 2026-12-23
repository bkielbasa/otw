//! SAFEARRAYs as Windows lays them out (sa1609.c round sa): the
//! descriptor (cDims, fFeatures, cbElements, cLocks, pvData, then the
//! bounds, the last dimension first) after 16 hidden bytes holding the
//! element type as a DWORD at -4 (FADF_HAVEVARTYPE), the interface's
//! IID at -16 (FADF_HAVEIID) or the IRecordInfo pointer just before the
//! descriptor (FADF_RECORD).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::abi::Mem;
use super::pinning;
use super::value::*;
use super::variant;

pub const FADF_AUTO: u16 = 0x0001;
pub const FADF_STATIC: u16 = 0x0002;
pub const FADF_EMBEDDED: u16 = 0x0004;
pub const FADF_FIXEDSIZE: u16 = 0x0010;
pub const FADF_RECORD: u16 = 0x0020;
pub const FADF_HAVEIID: u16 = 0x0040;
pub const FADF_HAVEVARTYPE: u16 = 0x0080;
pub const FADF_BSTR: u16 = 0x0100;
pub const FADF_UNKNOWN: u16 = 0x0200;
pub const FADF_DISPATCH: u16 = 0x0400;
pub const FADF_VARIANT: u16 = 0x0800;
pub const FADF_CREATEVECTOR: u16 = 0x2000;

/// The hidden bytes before a descriptor.
const HIDDEN: u64 = 16;

/// IID_IUnknown and IID_IDispatch.
const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IDISPATCH: [u8; 16] = [0, 4, 2, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// IRecordInfo's methods used here (vtable slots).
const RECORD_CLEAR: u64 = 4;
const RECORD_COPY: u64 = 5;
const GET_SIZE: u64 = 8;

/// Where the fields are for the process's pointer size.
struct Layout {
    ptr: u64,
}

impl Layout {
    fn of(mem: &Mem) -> Layout {
        Layout { ptr: u64::from(mem.ptr) }
    }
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
    fn size(&self, dims: u32) -> u64 {
        self.bounds() + 8 * u64::from(dims)
    }
}

fn dims(mem: &mut Mem, sa: u64) -> u32 {
    u32::from(mem.u16(sa))
}

pub fn features(mem: &mut Mem, sa: u64) -> u16 {
    mem.u16(sa + 2)
}

fn set_features(mem: &mut Mem, sa: u64, value: u16) {
    mem.put_u16(sa + 2, value);
}

fn elem_size(mem: &mut Mem, sa: u64) -> u32 {
    mem.u32(sa + 4)
}

fn locks(mem: &mut Mem, sa: u64) -> u32 {
    mem.u32(sa + 8)
}

fn data(mem: &mut Mem, sa: u64) -> u64 {
    let at = sa + Layout::of(mem).data();
    mem.ptr_at(at)
}

/// The descriptor's pvData.
pub fn data_of(mem: &mut Mem, sa: u64) -> u64 {
    data(mem, sa)
}

fn set_data(mem: &mut Mem, sa: u64, value: u64) {
    let at = sa + Layout::of(mem).data();
    mem.put_ptr(at, value);
}

/// The descriptor's bound `index` (0: the last dimension's): elements
/// and lower bound.
fn bound(mem: &mut Mem, sa: u64, index: u32) -> (u32, i32) {
    let at = sa + Layout::of(mem).bounds() + 8 * u64::from(index);
    (mem.u32(at), mem.u32(at + 4) as i32)
}

fn set_bound(mem: &mut Mem, sa: u64, index: u32, value: (u32, i32)) {
    let at = sa + Layout::of(mem).bounds() + 8 * u64::from(index);
    mem.put_u32(at, value.0);
    mem.put_u32(at + 4, value.1 as u32);
}

/// How many elements the array holds (None: more than fit).
fn count(mem: &mut Mem, sa: u64) -> Option<u64> {
    let mut total: u64 = 1;
    for index in 0..dims(mem, sa) {
        total = total.checked_mul(u64::from(bound(mem, sa, index).0))?;
    }
    Some(total)
}

fn record_info(mem: &mut Mem, sa: u64) -> u64 {
    let ptr = u64::from(mem.ptr);
    mem.ptr_at(sa - ptr)
}

/// The types an array is made of (CreateVector's NULL for the others).
fn array_type(vt: u16) -> bool {
    matches!(vt, 2..=14 | 16..=23 | VT_INT_PTR | VT_UINT_PTR)
}

/// A descriptor of `dims` dimensions, zeroed, with its hidden bytes.
fn alloc_descriptor(mem: &mut Mem, dims: u32) -> u64 {
    let size = Layout::of(mem).size(dims);
    let block = mem.alloc((HIDDEN + size) as u32);
    if block == 0 {
        return 0;
    }
    let sa = block + HIDDEN;
    mem.put_u16(sa, dims as u16);
    sa
}

/// AllocDescriptorEx's features and hidden bytes for type `vt`.
fn set_type(mem: &mut Mem, sa: u64, vt: u16) {
    match vt {
        VT_RECORD => set_features(mem, sa, FADF_RECORD),
        VT_DISPATCH => {
            set_features(mem, sa, FADF_HAVEIID);
            mem.write(sa - 16, &IID_IDISPATCH);
        }
        VT_UNKNOWN => {
            set_features(mem, sa, FADF_HAVEIID);
            mem.write(sa - 16, &IID_IUNKNOWN);
        }
        _ => {
            set_features(mem, sa, FADF_HAVEVARTYPE);
            mem.put_u32(sa - 4, u32::from(vt));
        }
    }
}

/// The features that say how a type's elements are let go of.
fn element_features(vt: u16) -> u16 {
    match vt {
        VT_BSTR => FADF_BSTR,
        VT_UNKNOWN => FADF_UNKNOWN,
        VT_DISPATCH => FADF_DISPATCH,
        VT_VARIANT => FADF_VARIANT,
        _ => 0,
    }
}

pub fn alloc_descriptor_ex(mem: &mut Mem, vt: u16, dims: u32, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    if dims == 0 || dims > 0xFFFF {
        return E_INVALIDARG;
    }
    let sa = alloc_descriptor(mem, dims);
    if sa == 0 {
        return E_OUTOFMEMORY;
    }
    set_type(mem, sa, vt);
    mem.put_ptr(out, sa);
    S_OK
}

pub fn alloc_data(mem: &mut Mem, sa: u64) -> u32 {
    if sa == 0 {
        return E_INVALIDARG;
    }
    let Some(total) = count(mem, sa).and_then(|n| n.checked_mul(u64::from(elem_size(mem, sa)))).filter(|&n| n < 1 << 31) else {
        return E_OUTOFMEMORY;
    };
    let block = mem.alloc(total as u32);
    if block == 0 {
        return E_OUTOFMEMORY;
    }
    set_data(mem, sa, block);
    S_OK
}

/// SafeArrayCreate(Ex) and CreateVector(Ex): the bounds given first
/// dimension first, kept last first; `extra` the IRecordInfo of a
/// VT_RECORD array (its GetSize the element size) or the IID of an
/// interfaces' one.
pub fn create(mem: &mut Mem, vt: u16, bounds: &[(u32, i32)], extra: u64, vector: bool) -> u64 {
    if bounds.is_empty() {
        return 0;
    }
    let record = vt == VT_RECORD;
    if record && extra == 0 || !record && !array_type(vt) {
        return 0;
    }
    let sa = alloc_descriptor(mem, bounds.len() as u32);
    if sa == 0 {
        return 0;
    }
    set_type(mem, sa, vt);
    let mut features = features(mem, sa) | element_features(vt);
    if vector {
        features |= FADF_CREATEVECTOR;
    }
    set_features(mem, sa, features);
    let size = if record {
        let out = mem.alloc(4);
        mem.call_method(extra, GET_SIZE, &[out]);
        let size = mem.u32(out);
        mem.free(out);
        mem.add_ref(extra);
        let ptr = u64::from(mem.ptr);
        mem.put_ptr(sa - ptr, extra);
        size
    } else {
        if extra != 0 && matches!(vt, VT_DISPATCH | VT_UNKNOWN) {
            let iid = mem.read(extra, 16);
            mem.write(sa - 16, &iid);
        }
        element_size(vt, mem.ptr)
    };
    mem.put_u32(sa + 4, size);
    let n = bounds.len() as u32;
    for (index, &b) in bounds.iter().enumerate() {
        set_bound(mem, sa, n - 1 - index as u32, b);
    }
    if alloc_data(mem, sa) != S_OK {
        destroy_descriptor(mem, sa);
        return 0;
    }
    sa
}

/// The elements of `count` at `at` let go of as the array's features
/// say: strings freed, interfaces released, VARIANTs cleared, records
/// cleared.
fn clear_elements(mem: &mut Mem, sa: u64, at: u64, count: u64) {
    let features = features(mem, sa);
    let size = u64::from(elem_size(mem, sa));
    for i in 0..count {
        let element = at + i * size;
        if features & FADF_BSTR != 0 {
            let s = mem.ptr_at(element);
            mem.free_bstr(s);
            mem.put_ptr(element, 0);
        } else if features & (FADF_UNKNOWN | FADF_DISPATCH) != 0 {
            let object = mem.ptr_at(element);
            mem.release(object);
            mem.put_ptr(element, 0);
        } else if features & FADF_VARIANT != 0 {
            variant::clear(mem, element);
        } else if features & FADF_RECORD != 0 {
            let info = record_info(mem, sa);
            if info != 0 {
                mem.call_method(info, RECORD_CLEAR, &[element]);
            }
        }
    }
}

pub fn destroy_data(mem: &mut Mem, sa: u64) -> u32 {
    if sa == 0 {
        return S_OK;
    }
    if locks(mem, sa) != 0 {
        return DISP_E_ARRAYISLOCKED;
    }
    let at = data(mem, sa);
    if at == 0 {
        return S_OK;
    }
    let n = count(mem, sa).unwrap_or(0);
    clear_elements(mem, sa, at, n);
    if pinning::descriptor_pinned(mem, sa) {
        // SafeArrayAddRef's array (`pinning`): its data zeroed and kept
        // for the pins' last release.
        let size = n.saturating_mul(u64::from(elem_size(mem, sa))).min(1 << 31);
        mem.write(at, &vec![0; size as usize]);
        let features = features(mem, sa);
        if features & (FADF_STATIC | FADF_AUTO | FADF_EMBEDDED) == 0 {
            if features & FADF_CREATEVECTOR != 0 || pinning::freed_with_descriptor(mem, sa, at) {
                // A vector's data, kept where it is (SafeArrayDestroy
                // leaves pvData and the features as they were).
                pinning::free_with_descriptor(mem, sa, at);
            } else {
                set_data(mem, sa, 0);
                if pinning::data_pinned(mem, at) {
                    pinning::data_destroyed(mem, at);
                } else {
                    mem.free(at);
                }
            }
        }
        return S_OK;
    }
    if features(mem, sa) & (FADF_STATIC | FADF_AUTO | FADF_EMBEDDED) == 0 {
        mem.free(at);
        set_data(mem, sa, 0);
    }
    S_OK
}

pub fn destroy_descriptor(mem: &mut Mem, sa: u64) -> u32 {
    if sa == 0 {
        return S_OK;
    }
    if locks(mem, sa) != 0 {
        return DISP_E_ARRAYISLOCKED;
    }
    let dead = pinning::freed_with_descriptor(mem, sa, sa - HIDDEN);
    if features(mem, sa) & FADF_RECORD != 0 && !dead {
        let info = record_info(mem, sa);
        mem.release(info);
    }
    if features(mem, sa) & (FADF_AUTO | FADF_EMBEDDED) == 0 {
        if pinning::descriptor_pinned(mem, sa) {
            pinning::descriptor_destroyed(mem, sa, vec![sa - HIDDEN]);
        } else {
            mem.free(sa - HIDDEN);
        }
    }
    S_OK
}

pub fn destroy(mem: &mut Mem, sa: u64) -> u32 {
    if sa == 0 {
        return S_OK;
    }
    if locks(mem, sa) != 0 {
        return DISP_E_ARRAYISLOCKED;
    }
    let hr = destroy_data(mem, sa);
    if hr != S_OK {
        return hr;
    }
    destroy_descriptor(mem, sa)
}

/// Element `i`'s copy from `from` into `to` as the features say.
fn copy_element(mem: &mut Mem, sa: u64, from: u64, to: u64) -> u32 {
    let features = features(mem, sa);
    let size = elem_size(mem, sa) as usize;
    if features & FADF_BSTR != 0 {
        let s = mem.ptr_at(from);
        let copied = match mem.bstr(s) {
            Some(units) => mem.alloc_bstr(&units),
            None => 0,
        };
        mem.put_ptr(to, copied);
    } else if features & (FADF_UNKNOWN | FADF_DISPATCH) != 0 {
        let object = mem.ptr_at(from);
        mem.add_ref(object);
        mem.put_ptr(to, object);
    } else if features & FADF_VARIANT != 0 {
        mem.put_u16(to, VT_EMPTY);
        return variant::copy(mem, to, from);
    } else if features & FADF_RECORD != 0 {
        let info = record_info(mem, sa);
        if info != 0 {
            mem.call_method(info, RECORD_COPY, &[from, to]);
        }
    } else {
        let bytes = mem.read(from, size);
        mem.write(to, &bytes);
    }
    S_OK
}

/// SafeArrayCopy(sa, &out): a new array of the same shape and type (no
/// FADF_CREATEVECTOR, no locks), its elements copied deep.
pub fn copy(mem: &mut Mem, sa: u64, out: u64) -> u32 {
    if out == 0 {
        return E_INVALIDARG;
    }
    if sa == 0 {
        mem.put_ptr(out, 0);
        return S_OK;
    }
    let n = dims(mem, sa);
    let new = alloc_descriptor(mem, n);
    if new == 0 {
        return E_OUTOFMEMORY;
    }
    let layout = Layout::of(mem);
    let hidden = mem.read(sa - HIDDEN, HIDDEN as usize);
    mem.write(new - HIDDEN, &hidden);
    let head = mem.read(sa, 8);
    mem.write(new, &head);
    let keep = FADF_RECORD | FADF_HAVEIID | FADF_HAVEVARTYPE | FADF_BSTR | FADF_UNKNOWN | FADF_DISPATCH | FADF_VARIANT;
    let features = features(mem, sa) & keep;
    set_features(mem, new, features);
    mem.put_u32(new + 8, 0);
    let bounds = mem.read(sa + layout.bounds(), 8 * n as usize);
    mem.write(new + layout.bounds(), &bounds);
    if features & FADF_RECORD != 0 {
        let info = record_info(mem, sa);
        mem.add_ref(info);
    }
    let from = data(mem, sa);
    if from != 0 {
        let hr = alloc_data(mem, new);
        if hr != S_OK {
            destroy_descriptor(mem, new);
            return hr;
        }
        let to = data(mem, new);
        let size = u64::from(elem_size(mem, sa));
        for i in 0..count(mem, sa).unwrap_or(0) {
            copy_element(mem, sa, from + i * size, to + i * size);
        }
    }
    mem.put_ptr(out, new);
    S_OK
}

/// SafeArrayCopyData(src, dst): the shapes the same, `dst`'s elements
/// let go of and `src`'s copied in.
pub fn copy_data(mem: &mut Mem, src: u64, dst: u64) -> u32 {
    if src == 0 || dst == 0 {
        return E_INVALIDARG;
    }
    let n = dims(mem, src);
    if n != dims(mem, dst) || elem_size(mem, src) != elem_size(mem, dst) {
        return E_INVALIDARG;
    }
    for index in 0..n {
        if bound(mem, src, index) != bound(mem, dst, index) {
            return E_INVALIDARG;
        }
    }
    let total = count(mem, src).unwrap_or(0);
    let (from, to) = (data(mem, src), data(mem, dst));
    if from == 0 || to == 0 {
        return E_INVALIDARG;
    }
    clear_elements(mem, dst, to, total);
    let size = u64::from(elem_size(mem, src));
    for i in 0..total {
        copy_element(mem, src, from + i * size, to + i * size);
    }
    S_OK
}

/// SafeArrayRedim(sa, &bound): the last dimension's bound (the
/// descriptor's first) changed, the elements past a new end let go of,
/// new ones zeroed; a locked or fixed-size array refused.
pub fn redim(mem: &mut Mem, sa: u64, new_bound: u64) -> u32 {
    if sa == 0 || new_bound == 0 {
        return E_INVALIDARG;
    }
    if locks(mem, sa) != 0 || features(mem, sa) & FADF_FIXEDSIZE != 0 {
        return DISP_E_ARRAYISLOCKED;
    }
    let elements = mem.u32(new_bound);
    let lower = mem.u32(new_bound + 4) as i32;
    let old_total = count(mem, sa).unwrap_or(0);
    let (old_elements, _) = bound(mem, sa, 0);
    let rest = if old_elements == 0 {
        (1..dims(mem, sa)).map(|i| u64::from(bound(mem, sa, i).0)).product::<u64>()
    } else {
        old_total / u64::from(old_elements)
    };
    let new_total = rest * u64::from(elements);
    let size = u64::from(elem_size(mem, sa));
    let at = data(mem, sa);
    if new_total < old_total && at != 0 {
        clear_elements(mem, sa, at + new_total * size, old_total - new_total);
    }
    if new_total != old_total || at == 0 {
        let Some(bytes) = new_total.checked_mul(size).filter(|&n| n < 1 << 31) else {
            return E_OUTOFMEMORY;
        };
        let block = mem.alloc(bytes as u32);
        if block == 0 {
            return E_OUTOFMEMORY;
        }
        if at != 0 {
            let keep = old_total.min(new_total) * size;
            let old = mem.read(at, keep as usize);
            mem.write(block, &old);
            if features(mem, sa) & (FADF_STATIC | FADF_AUTO | FADF_EMBEDDED) == 0 {
                mem.free(at);
            }
        }
        set_data(mem, sa, block);
    }
    // The data no longer follows the descriptor in one block.
    let f = features(mem, sa);
    set_features(mem, sa, f & !FADF_CREATEVECTOR);
    set_bound(mem, sa, 0, (elements, lower));
    S_OK
}

/// The address of the element at the indices at `indices` (first
/// dimension first, the fastest to change).
fn element_at(mem: &mut Mem, sa: u64, indices: u64) -> Result<u64, u32> {
    if sa == 0 || indices == 0 {
        return Err(E_INVALIDARG);
    }
    let n = dims(mem, sa);
    let mut offset: u64 = 0;
    let mut stride: u64 = 1;
    for i in 0..n {
        let index = mem.u32(indices + 4 * u64::from(i)) as i32;
        let (elements, lower) = bound(mem, sa, n - 1 - i);
        let relative = i64::from(index) - i64::from(lower);
        if relative < 0 || relative >= i64::from(elements) {
            return Err(DISP_E_BADINDEX);
        }
        offset += relative as u64 * stride;
        stride *= u64::from(elements);
    }
    Ok(data(mem, sa) + offset * u64::from(elem_size(mem, sa)))
}

pub fn get_element(mem: &mut Mem, sa: u64, indices: u64, out: u64) -> u32 {
    if out == 0 || sa != 0 && data(mem, sa) == 0 {
        // No data (a pinned array destroyed: sa1609.c ms1636 a2).
        return E_INVALIDARG;
    }
    let element = match element_at(mem, sa, indices) {
        Ok(at) => at,
        Err(hr) => return hr,
    };
    let features = features(mem, sa);
    if features & FADF_BSTR != 0 {
        // A NULL element is an empty string to the caller.
        let s = mem.ptr_at(element);
        let units = mem.bstr(s).unwrap_or_default();
        let copied = mem.alloc_bstr(&units);
        mem.put_ptr(out, copied);
        return S_OK;
    }
    if features & FADF_RECORD != 0 {
        let info = record_info(mem, sa);
        mem.add_ref(info);
        mem.call_method(info, RECORD_COPY, &[element, out]);
        mem.release(info);
        return S_OK;
    }
    copy_element(mem, sa, element, out)
}

pub fn put_element(mem: &mut Mem, sa: u64, indices: u64, value: u64) -> u32 {
    let element = match element_at(mem, sa, indices) {
        Ok(at) => at,
        Err(hr) => return hr,
    };
    let features = features(mem, sa);
    if features & FADF_BSTR != 0 {
        let copied = match mem.bstr(value) {
            Some(units) => mem.alloc_bstr(&units),
            None => 0,
        };
        let old = mem.ptr_at(element);
        mem.free_bstr(old);
        mem.put_ptr(element, copied);
    } else if features & (FADF_UNKNOWN | FADF_DISPATCH) != 0 {
        mem.add_ref(value);
        let old = mem.ptr_at(element);
        mem.release(old);
        mem.put_ptr(element, value);
    } else if features & FADF_VARIANT != 0 {
        if value == 0 {
            return E_INVALIDARG;
        }
        return variant::copy(mem, element, value);
    } else if features & FADF_RECORD != 0 {
        let info = record_info(mem, sa);
        mem.add_ref(info);
        mem.call_method(info, RECORD_COPY, &[value, element]);
        mem.release(info);
    } else {
        if value == 0 {
            return E_INVALIDARG;
        }
        let size = elem_size(mem, sa) as usize;
        let bytes = mem.read(value, size);
        mem.write(element, &bytes);
    }
    S_OK
}

pub fn get_vartype(mem: &mut Mem, sa: u64, out: u64) -> u32 {
    if sa == 0 || out == 0 {
        return E_INVALIDARG;
    }
    let features = features(mem, sa);
    let vt = if features & FADF_RECORD != 0 {
        VT_RECORD
    } else if features & FADF_HAVEIID != 0 {
        if features & FADF_DISPATCH != 0 {
            VT_DISPATCH
        } else {
            VT_UNKNOWN
        }
    } else if features & FADF_HAVEVARTYPE != 0 {
        mem.u32(sa - 4) as u16
    } else {
        return E_INVALIDARG;
    };
    mem.put_u16(out, vt);
    S_OK
}

/// SafeArray* by name: `a` the arguments.
pub fn call(mem: &mut Mem, name: &str, a: &[u64]) -> Option<u64> {
    let ok = |hr: u32| Some(u64::from(hr));
    match name {
        "SafeArrayCreate" | "SafeArrayCreateEx" => {
            let n = a[1] as u32;
            if a[2] == 0 || n == 0 || n > 0xFFFF {
                return Some(0);
            }
            let bounds: Vec<(u32, i32)> = (0..u64::from(n)).map(|i| (mem.u32(a[2] + 8 * i), mem.u32(a[2] + 8 * i + 4) as i32)).collect();
            let extra = if name == "SafeArrayCreateEx" { a[3] } else { 0 };
            Some(create(mem, a[0] as u16, &bounds, extra, false))
        }
        "SafeArrayCreateVector" | "SafeArrayCreateVectorEx" => {
            let extra = if name == "SafeArrayCreateVectorEx" { a[3] } else { 0 };
            Some(create(mem, a[0] as u16, &[(a[2] as u32, a[1] as u32 as i32)], extra, true))
        }
        "SafeArrayAllocDescriptor" => {
            let (n, out) = (a[0] as u32, a[1]);
            if out == 0 {
                return ok(E_POINTER);
            }
            if n == 0 || n > 0xFFFF {
                return ok(E_INVALIDARG);
            }
            let sa = alloc_descriptor(mem, n);
            if sa == 0 {
                return ok(E_OUTOFMEMORY);
            }
            mem.put_ptr(out, sa);
            ok(S_OK)
        }
        "SafeArrayAllocDescriptorEx" => ok(alloc_descriptor_ex(mem, a[0] as u16, a[1] as u32, a[2])),
        "SafeArrayAllocData" => ok(alloc_data(mem, a[0])),
        "SafeArrayDestroy" => ok(destroy(mem, a[0])),
        "SafeArrayDestroyData" => {
            let hr = destroy_data(mem, a[0]);
            if hr == S_OK && a[0] != 0 && pinning::descriptor_pinned(mem, a[0]) {
                // A pinned vector's data let go of by itself: no longer
                // the descriptor's (sa1609.c ms1636 s4: 2080 -> 0080).
                let f = features(mem, a[0]);
                set_features(mem, a[0], f & !FADF_CREATEVECTOR);
            }
            ok(hr)
        }
        "SafeArrayDestroyDescriptor" => ok(destroy_descriptor(mem, a[0])),
        "SafeArrayCopy" => ok(copy(mem, a[0], a[1])),
        "SafeArrayCopyData" => ok(copy_data(mem, a[0], a[1])),
        "SafeArrayRedim" => ok(redim(mem, a[0], a[1])),
        "SafeArrayGetDim" => Some(if a[0] == 0 { 0 } else { u64::from(dims(mem, a[0])) }),
        "SafeArrayGetElemsize" => Some(if a[0] == 0 { 0 } else { u64::from(elem_size(mem, a[0])) }),
        "SafeArrayGetUBound" | "SafeArrayGetLBound" => {
            let (sa, dim, out) = (a[0], a[1] as u32, a[2]);
            if sa == 0 || out == 0 {
                return ok(E_INVALIDARG);
            }
            let n = dims(mem, sa);
            if dim == 0 || dim > n {
                return ok(DISP_E_BADINDEX);
            }
            let (elements, lower) = bound(mem, sa, n - dim);
            let value = if name == "SafeArrayGetLBound" { lower } else { lower.wrapping_add(elements as i32).wrapping_sub(1) };
            mem.put_u32(out, value as u32);
            ok(S_OK)
        }
        "SafeArrayLock" | "SafeArrayAccessData" => {
            let sa = a[0];
            if sa == 0 || name == "SafeArrayAccessData" && a[1] == 0 {
                return ok(E_INVALIDARG);
            }
            let n = locks(mem, sa);
            if n >= 0xFFFF {
                return ok(E_UNEXPECTED);
            }
            mem.put_u32(sa + 8, n + 1);
            if name == "SafeArrayAccessData" {
                let at = data(mem, sa);
                mem.put_ptr(a[1], at);
            }
            ok(S_OK)
        }
        "SafeArrayUnlock" | "SafeArrayUnaccessData" => {
            let sa = a[0];
            if sa == 0 {
                return ok(E_INVALIDARG);
            }
            let n = locks(mem, sa);
            if n == 0 {
                return ok(E_UNEXPECTED);
            }
            mem.put_u32(sa + 8, n - 1);
            ok(S_OK)
        }
        "SafeArrayGetElement" => ok(get_element(mem, a[0], a[1], a[2])),
        "SafeArrayPutElement" => ok(put_element(mem, a[0], a[1], a[2])),
        "SafeArrayPtrOfIndex" => {
            if a[2] == 0 {
                return ok(E_INVALIDARG);
            }
            match element_at(mem, a[0], a[1]) {
                Ok(at) => {
                    mem.put_ptr(a[2], at);
                    ok(S_OK)
                }
                Err(hr) => ok(hr),
            }
        }
        "SafeArrayGetVartype" => ok(get_vartype(mem, a[0], a[1])),
        "SafeArraySetIID" | "SafeArrayGetIID" => {
            let (sa, guid) = (a[0], a[1]);
            if sa == 0 || guid == 0 || features(mem, sa) & FADF_HAVEIID == 0 {
                return ok(E_INVALIDARG);
            }
            if name == "SafeArraySetIID" {
                let iid = mem.read(guid, 16);
                mem.write(sa - 16, &iid);
            } else {
                let iid = mem.read(sa - 16, 16);
                mem.write(guid, &iid);
            }
            ok(S_OK)
        }
        "SafeArraySetRecordInfo" | "SafeArrayGetRecordInfo" => {
            let sa = a[0];
            if sa == 0 || features(mem, sa) & FADF_RECORD == 0 {
                return ok(E_INVALIDARG);
            }
            let ptr = u64::from(mem.ptr);
            if name == "SafeArraySetRecordInfo" {
                let old = record_info(mem, sa);
                mem.add_ref(a[1]);
                mem.release(old);
                mem.put_ptr(sa - ptr, a[1]);
            } else {
                if a[1] == 0 {
                    return ok(E_INVALIDARG);
                }
                let info = record_info(mem, sa);
                mem.add_ref(info);
                mem.put_ptr(a[1], info);
            }
            ok(S_OK)
        }
        _ => None,
    }
}
