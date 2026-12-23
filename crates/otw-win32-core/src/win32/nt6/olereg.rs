//! What OLE32 reads of a class's registration (#1624): OleRegGetUserType,
//! OleRegGetMiscStatus, OleRegEnumVerbs, OleRegEnumFormatEtc, the TreatAs
//! emulation (CoTreatAsClass, CoGetTreatAsClass) and AutoConvertTo
//! (OleSetAutoConvert, OleGetAutoConvert), as measured on Windows
//! (`scripts/windows-oracle/ole1624.c`, its `usertype`, `misc`, `verb`,
//! `format`, `treatas` and `autoconvert` lines):
//!
//! - a class with no `CLSID\{...}` key is REGDB_E_CLASSNOTREG (NULL or 0
//!   written); a NULL out pointer E_INVALIDARG;
//! - the user type: `AuxUserType\2` (short) and `\3` (the application's
//!   name), else the class's default value, which every other form gives;
//! - MiscStatus: `MiscStatus\<aspect>`, else `MiscStatus`'s default, read
//!   as a decimal number (`0x10` is 0); none at all is S_OK and 0;
//! - verbs: `Verb\<number>` = `name,menu flags,attributes` (missing ones
//!   0 and OLEVERBATTRIB_ONCONTAINERMENU), in the order of their numbers
//!   (a key that is no number is verb 0); no `Verb` key OLEOBJ_E_NOVERBS;
//! - formats: `DataFormats\GetSet\<n>` = `format,aspect,tymed,direction`
//!   (the format a number or a registered format's name), those of the
//!   direction asked for, in their keys' order; no `GetSet` key
//!   REGDB_E_KEYMISSING;
//! - TreatAs: `TreatAs`'s default; CoGetTreatAsClass S_FALSE and the class
//!   itself without one; CoTreatAsClass of the class itself or of
//!   CLSID_NULL takes it away; the class it names need not be registered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::typeinfo::write_ptr;
use crate::win32::registry;
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const E_UNEXPECTED: u64 = 0x8000_FFFF;
pub(super) const REGDB_E_CLASSNOTREG: u64 = 0x8004_0154;
pub(super) const REGDB_E_KEYMISSING: u64 = 0x8004_0152;
/// What a class with no user type of its own answers (not measured).
const REGDB_E_INVALIDVALUE: u64 = 0x8004_0153;
const OLEOBJ_E_NOVERBS: u64 = 0x8004_0180;
/// OLEVERBATTRIB_ONCONTAINERMENU: a verb's attributes when its value gives none.
const ONCONTAINERMENU: u32 = 2;

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IENUMOLEVERB: [u8; 16] = [0x04, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IENUMFORMATETC: [u8; 16] = [0x03, 1, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// IEnumOLEVERB's and IEnumFORMATETC's methods, in their vtables' order.
pub const VERB_METHODS: &[&str] = &["OleVerbs_QueryInterface", "OleVerbs_AddRef", "OleVerbs_Release", "OleVerbs_Next", "OleVerbs_Skip", "OleVerbs_Reset", "OleVerbs_Clone"];
pub const FORMAT_METHODS: &[&str] = &["OleFormats_QueryInterface", "OleFormats_AddRef", "OleFormats_Release", "OleFormats_Next", "OleFormats_Skip", "OleFormats_Reset", "OleFormats_Clone"];

/// A verb: number, name, menu flags, attributes.
#[derive(Clone, Debug, PartialEq)]
pub struct Verb {
    pub verb: i32,
    pub name: Vec<u16>,
    pub flags: u32,
    pub attribs: u32,
}

/// A FORMATETC without a target device: format, aspect, tymed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub cf: u16,
    pub aspect: u32,
    pub tymed: u32,
}

#[derive(Clone, Debug)]
enum Items {
    Verbs(Vec<Verb>),
    Formats(Vec<Format>),
}

impl Items {
    fn len(&self) -> usize {
        match self {
            Items::Verbs(v) => v.len(),
            Items::Formats(f) => f.len(),
        }
    }
}

#[derive(Debug)]
struct Enumerator {
    items: Items,
    at: usize,
    refs: u32,
}

#[derive(Debug, Default)]
struct Enumerators {
    objects: BTreeMap<u64, Enumerator>,
    verb_vtable: u64,
    format_vtable: u64,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "OleVerbs_AddRef" | "OleVerbs_Release" | "OleVerbs_Reset" | "OleFormats_AddRef" | "OleFormats_Release" | "OleFormats_Reset" => 1,
        "OleVerbs_Skip" | "OleVerbs_Clone" | "OleFormats_Skip" | "OleFormats_Clone" => 2,
        "OleVerbs_QueryInterface" | "OleFormats_QueryInterface" => 3,
        "OleVerbs_Next" | "OleFormats_Next" => 4,
        "OleRegEnumVerbs" | "CoTreatAsClass" | "CoGetTreatAsClass" | "OleSetAutoConvert" | "OleGetAutoConvert" => 2,
        "OleRegGetUserType" | "OleRegGetMiscStatus" | "OleRegEnumFormatEtc" => 3,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if let Some(method) = name.strip_prefix("OleVerbs_").or_else(|| name.strip_prefix("OleFormats_")) {
        return Some(enum_method(ctx, memory, method, a));
    }
    let guid = |memory: &mut dyn GuestMemory, at: u64| super::moniker::guid_at(memory, at);
    Some(match name {
        "OleRegGetUserType" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = guid(memory, a[0]);
            match user_type(&clsid, a[1] as u32) {
                Ok(text) => {
                    let at = super::moniker::task_string(ctx, memory, &text);
                    write_ptr(memory, a[2], at);
                    if at == 0 {
                        E_OUTOFMEMORY
                    } else {
                        S_OK
                    }
                }
                Err(hr) => {
                    write_ptr(memory, a[2], 0);
                    hr
                }
            }
        }
        "OleRegGetMiscStatus" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = guid(memory, a[0]);
            let (hr, status) = match misc_status(&clsid, a[1] as u32) {
                Ok(status) => (S_OK, status),
                Err(hr) => (hr, 0),
            };
            let _ = memory.write_bytes_at(a[2], &status.to_le_bytes());
            hr
        }
        "OleRegEnumVerbs" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = guid(memory, a[0]);
            out_enum(ctx, memory, a[1], verbs(&clsid).map(Items::Verbs))
        }
        "OleRegEnumFormatEtc" => {
            if a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = guid(memory, a[0]);
            let found = formats(ctx, &clsid, a[1] as u32);
            out_enum(ctx, memory, a[2], found.map(Items::Formats))
        }
        "CoGetTreatAsClass" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = guid(memory, a[0]);
            let (hr, new) = match treat_as(&clsid) {
                Some(new) => (S_OK, new),
                None => (S_FALSE, clsid),
            };
            let _ = memory.write_bytes_at(a[1], &new);
            hr
        }
        "CoTreatAsClass" => {
            let clsid = guid(memory, a[0]);
            let new = if a[1] == 0 { [0; 16] } else { guid(memory, a[1]) };
            set_treat_as(&clsid, &new)
        }
        "OleSetAutoConvert" => {
            let clsid = guid(memory, a[0]);
            let new = if a[1] == 0 { [0; 16] } else { guid(memory, a[1]) };
            let key = class_key(&clsid);
            if !registry::key_exists(&key) {
                return Some(REGDB_E_CLASSNOTREG);
            }
            if new == [0; 16] {
                registry::delete_value(&key, "AutoConvertTo");
            } else {
                registry::set_string(&key, "AutoConvertTo", crate::win32::shell::guid_text(&new).as_bytes());
            }
            S_OK
        }
        "OleGetAutoConvert" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = guid(memory, a[0]);
            let (hr, new) = match auto_convert(&clsid) {
                Ok(new) => (S_OK, new),
                Err(hr) => (hr, [0; 16]),
            };
            let _ = memory.write_bytes_at(a[1], &new);
            hr
        }
        _ => return None,
    })
}

/// `HKEY_CLASSES_ROOT\CLSID\{...}`.
pub(super) fn class_key(clsid: &[u8; 16]) -> String {
    format!("HKEY_CLASSES_ROOT\\CLSID\\{}", crate::win32::shell::guid_text(clsid))
}

/// A key's value as text (the registry's bytes are the ANSI code page's).
fn text(key: &str, value: &str) -> Option<Vec<u16>> {
    registry::query(key, value).map(|(_, bytes)| crate::win32::unicode::cp_to_wide(1252, &bytes))
}

fn utf8(key: &str, value: &str) -> Option<String> {
    text(key, value).map(|units| String::from_utf16_lossy(&units))
}

/// The class's user type of `form` (USERCLASSTYPE_FULL 1, SHORT 2, APPNAME 3).
pub fn user_type(clsid: &[u8; 16], form: u32) -> Result<Vec<u16>, u64> {
    let key = class_key(clsid);
    if !registry::key_exists(&key) {
        return Err(REGDB_E_CLASSNOTREG);
    }
    let aux = if matches!(form, 2 | 3) { text(&format!("{key}\\AuxUserType\\{form}"), "") } else { None };
    aux.or_else(|| text(&key, "")).ok_or(REGDB_E_INVALIDVALUE)
}

/// C's `atol`: the leading decimal number (0 for none).
fn atol(text: &str) -> i32 {
    let text = text.trim_start();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let value = digits.bytes().take_while(u8::is_ascii_digit).fold(0i64, |v, d| (v * 10 + i64::from(d - b'0')).min(i64::from(u32::MAX)));
    (sign * value) as i32
}

/// The class's MiscStatus for `aspect`.
pub fn misc_status(clsid: &[u8; 16], aspect: u32) -> Result<u32, u64> {
    let key = class_key(clsid);
    if !registry::key_exists(&key) {
        return Err(REGDB_E_CLASSNOTREG);
    }
    let misc = format!("{key}\\MiscStatus");
    let value = utf8(&format!("{misc}\\{aspect}"), "").or_else(|| utf8(&misc, ""));
    Ok(value.map_or(0, |v| atol(&v) as u32))
}

/// Subkey names in the registry's order (by name, without case).
fn sorted_subkeys(key: &str) -> Vec<String> {
    let mut names = registry::subkeys(key);
    names.sort_by_key(|n| n.to_ascii_uppercase());
    names
}

/// The class's verbs, by number.
pub fn verbs(clsid: &[u8; 16]) -> Result<Vec<Verb>, u64> {
    let key = class_key(clsid);
    if !registry::key_exists(&key) {
        return Err(REGDB_E_CLASSNOTREG);
    }
    let verb_key = format!("{key}\\Verb");
    if !registry::key_exists(&verb_key) {
        return Err(OLEOBJ_E_NOVERBS);
    }
    let mut found = Vec::new();
    for name in sorted_subkeys(&verb_key) {
        let value = text(&format!("{verb_key}\\{name}"), "").unwrap_or_default();
        let mut fields = value.split(|&c| c == u16::from(b','));
        let verb_name = fields.next().unwrap_or(&[]).to_vec();
        let mut number = |default: u32| fields.next().map_or(default, |f| atol(&String::from_utf16_lossy(f)) as u32);
        let flags = number(0);
        let attribs = number(ONCONTAINERMENU);
        found.push(Verb { verb: atol(&name), name: verb_name, flags, attribs });
    }
    found.sort_by_key(|v| v.verb);
    if found.is_empty() {
        return Err(OLEOBJ_E_NOVERBS);
    }
    Ok(found)
}

/// A clipboard format's number: a number, or a registered format's name.
fn format_number(ctx: &ApiContext, text: &str) -> u16 {
    let text = text.trim();
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        return atol(text) as u16;
    }
    crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, text) as u16
}

/// The class's formats of direction `direction` (DATADIR_GET 1, SET 2).
pub fn formats(ctx: &ApiContext, clsid: &[u8; 16], direction: u32) -> Result<Vec<Format>, u64> {
    let key = class_key(clsid);
    if !registry::key_exists(&key) {
        return Err(REGDB_E_CLASSNOTREG);
    }
    let get_set = format!("{key}\\DataFormats\\GetSet");
    if !registry::key_exists(&get_set) {
        return Err(REGDB_E_KEYMISSING);
    }
    let mut found = Vec::new();
    for name in sorted_subkeys(&get_set) {
        let value = utf8(&format!("{get_set}\\{name}"), "").unwrap_or_default();
        let fields: Vec<&str> = value.split(',').collect();
        let number = |i: usize| fields.get(i).map_or(0, |f| atol(f) as u32);
        if number(3) & direction == 0 {
            continue;
        }
        found.push(Format { cf: format_number(ctx, fields.first().copied().unwrap_or("")), aspect: number(1), tymed: number(2) });
    }
    Ok(found)
}

/// The class `clsid` is treated as (its `TreatAs`), if any.
pub fn treat_as(clsid: &[u8; 16]) -> Option<[u8; 16]> {
    let value = utf8(&format!("{}\\TreatAs", class_key(clsid)), "")?;
    crate::win32::shell::parse_guid(value.trim()).filter(|new| new != clsid && *new != [0; 16])
}

fn set_treat_as(clsid: &[u8; 16], new: &[u8; 16]) -> u64 {
    let key = class_key(clsid);
    if !registry::key_exists(&key) {
        return REGDB_E_CLASSNOTREG;
    }
    if new == clsid || *new == [0; 16] {
        registry::delete_key(&format!("{key}\\TreatAs"));
    } else {
        registry::set_string(&format!("{key}\\TreatAs"), "", crate::win32::shell::guid_text(new).as_bytes());
    }
    S_OK
}

/// The class `clsid` converts to (its `AutoConvertTo`).
pub fn auto_convert(clsid: &[u8; 16]) -> Result<[u8; 16], u64> {
    let key = class_key(clsid);
    if !registry::key_exists(&key) {
        return Err(REGDB_E_CLASSNOTREG);
    }
    utf8(&key, "AutoConvertTo").and_then(|v| crate::win32::shell::parse_guid(v.trim())).ok_or(REGDB_E_KEYMISSING)
}

/// A new enumerator of `items` written at `out`, or the failure (NULL).
fn out_enum(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, items: Result<Items, u64>) -> u64 {
    match items {
        Ok(items) => {
            let object = new_enum(ctx, memory, items, 0);
            write_ptr(memory, out, object);
            if object == 0 {
                E_OUTOFMEMORY
            } else {
                S_OK
            }
        }
        Err(hr) => {
            write_ptr(memory, out, 0);
            hr
        }
    }
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, verbs: bool) -> u64 {
    let existing = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<Enumerators>();
        if verbs {
            state.verb_vtable
        } else {
            state.format_vtable
        }
    };
    if existing != 0 {
        return existing;
    }
    let names = if verbs { VERB_METHODS } else { FORMAT_METHODS };
    let size = memory.ptr_size();
    let Some(table) = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32) else { return 0 };
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<Enumerators>();
    if verbs {
        state.verb_vtable = u64::from(table);
    } else {
        state.format_vtable = u64::from(table);
    }
    u64::from(table)
}

fn new_enum(ctx: &ApiContext, memory: &mut dyn GuestMemory, items: Items, at: usize) -> u64 {
    let table = vtable(ctx, memory, matches!(items, Items::Verbs(_)));
    let Some(object) = ctx.shared.borrow_mut().heap.alloc(memory.ptr_size() + 8) else { return 0 };
    let object = u64::from(object);
    write_ptr(memory, object, table);
    ctx.shared.borrow_mut().ext.get_mut::<Enumerators>().objects.insert(object, Enumerator { items, at, refs: 1 });
    object
}

/// Write item `index` of `items` at `at` (an OLEVERB or a FORMATETC).
fn write_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, items: &Items, index: usize, at: u64) {
    let size = u64::from(memory.ptr_size());
    match items {
        Items::Verbs(verbs) => {
            // OLEVERB: lVerb, lpszVerbName, fuFlags, grfAttribs.
            let verb = &verbs[index];
            let _ = memory.write_bytes_at(at, &verb.verb.to_le_bytes());
            let name = super::moniker::task_string(ctx, memory, &verb.name);
            write_ptr(memory, at + size, name);
            let _ = memory.write_bytes_at(at + 2 * size, &verb.flags.to_le_bytes());
            let _ = memory.write_bytes_at(at + 2 * size + 4, &verb.attribs.to_le_bytes());
        }
        Items::Formats(formats) => {
            // FORMATETC: cfFormat, ptd, dwAspect, lindex, tymed.
            let format = formats[index];
            let _ = memory.write_bytes_at(at, &[0; 8][..size as usize]);
            let _ = memory.write_bytes_at(at, &format.cf.to_le_bytes());
            write_ptr(memory, at + size, 0);
            let _ = memory.write_bytes_at(at + 2 * size, &format.aspect.to_le_bytes());
            let _ = memory.write_bytes_at(at + 2 * size + 4, &(-1i32).to_le_bytes());
            let _ = memory.write_bytes_at(at + 2 * size + 8, &format.tymed.to_le_bytes());
        }
    }
}

/// An item's size in an array of them: OLEVERB's or FORMATETC's.
fn item_size(items: &Items, ptr: u64) -> u64 {
    match items {
        Items::Verbs(_) => 2 * ptr + 8,
        Items::Formats(_) => if ptr == 8 { 32 } else { 20 },
    }
}

fn enum_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    let this = a[0];
    let found = ctx.shared.borrow().ext.find::<Enumerators>().and_then(|s| s.objects.get(&this)).map(|e| (e.items.clone(), e.at));
    let Some((items, at)) = found else { return E_UNEXPECTED };
    let set_at = |ctx: &ApiContext, at: usize| {
        if let Some(e) = ctx.shared.borrow_mut().ext.get_mut::<Enumerators>().objects.get_mut(&this) {
            e.at = at;
        }
    };
    let refs = |ctx: &ApiContext, by: i32| -> u32 {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<Enumerators>();
        let Some(e) = state.objects.get_mut(&this) else { return 0 };
        e.refs = e.refs.saturating_add_signed(by);
        let left = e.refs;
        if left == 0 {
            state.objects.remove(&this);
        }
        left
    };
    match method {
        "QueryInterface" => {
            let iid = super::moniker::guid_at(memory, a[1]);
            let own = if matches!(items, Items::Verbs(_)) { IID_IENUMOLEVERB } else { IID_IENUMFORMATETC };
            if a[2] == 0 {
                return E_INVALIDARG;
            }
            if iid == IID_IUNKNOWN || iid == own {
                refs(ctx, 1);
                write_ptr(memory, a[2], this);
                S_OK
            } else {
                write_ptr(memory, a[2], 0);
                E_NOINTERFACE
            }
        }
        "AddRef" => u64::from(refs(ctx, 1)),
        "Release" => {
            let left = refs(ctx, -1);
            if left == 0 && this < 1 << 32 {
                ctx.shared.borrow_mut().heap.free(this as u32);
            }
            u64::from(left)
        }
        // Next(count, items, &fetched)
        "Next" => {
            let want = a[1] as usize;
            let size = item_size(&items, u64::from(memory.ptr_size()));
            let mut fetched = 0;
            while fetched < want && at + fetched < items.len() {
                write_item(ctx, memory, &items, at + fetched, a[2] + size * fetched as u64);
                fetched += 1;
            }
            set_at(ctx, at + fetched);
            if a[3] != 0 {
                let _ = memory.write_bytes_at(a[3], &(fetched as u32).to_le_bytes());
            }
            if fetched == want {
                S_OK
            } else {
                S_FALSE
            }
        }
        "Skip" => {
            let next = at + a[1] as usize;
            set_at(ctx, next.min(items.len()));
            if next <= items.len() {
                S_OK
            } else {
                S_FALSE
            }
        }
        "Reset" => {
            set_at(ctx, 0);
            S_OK
        }
        "Clone" => {
            if a[1] == 0 {
                return E_INVALIDARG;
            }
            let clone = new_enum(ctx, memory, items, at);
            write_ptr(memory, a[1], clone);
            if clone == 0 {
                E_OUTOFMEMORY
            } else {
                S_OK
            }
        }
        _ => E_UNEXPECTED,
    }
}

#[cfg(test)]
#[path = "olereg_tests.rs"]
pub(crate) mod tests;
