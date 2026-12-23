//! OLE's embedded objects in process (#1624): OleCreate, OleCreateEx,
//! OleLoad, OleSave, OleSaveToStream, OleLoadFromStream, OleCreateFromData,
//! OleQueryCreateFromData, OleQueryLinkFromData, OleSetContainedObject,
//! OleLockRunning, OleNoteObjectVisible, OleIsRunning, and what
//! OleCreateStaticFromData, OleCreateLinkFromData, OleCreateFromFile and
//! OleCreateLinkToFile refuse, each calling the object's methods in the
//! order Windows does (`scripts/windows-oracle/ole1624.c`, its
//! `olecreate`, `oleload`, `olesave`, `createfromdata`, `querycreate` and
//! `contained` lines):
//!
//! - OleCreate: the class object's CreateInstance(NULL, iid); with a client
//!   site the object's IOleObject (E_NOINTERFACE without one, the storage
//!   left alone) and its GetMiscStatus(DVASPECT_CONTENT); the storage given
//!   the class; IPersistStorage::InitNew(storage) and SetClientSite(site)
//!   (in the other order with OLEMISC_SETCLIENTSITEFIRST); for
//!   OLERENDER_DRAW and OLERENDER_FORMAT IRunnableObject::Run(NULL) and
//!   IOleCache::Cache(the format, ADVF_PRIMEFIRST) (for DRAW an empty
//!   format of DVASPECT_CONTENT); a FORMAT with no cache: the object's
//!   EnumFormatEtc and GetUserClassID, then Close(OLECLOSE_NOSAVE) and
//!   DV_E_CLIPFORMAT;
//! - OleLoad: the storage's class made (iid), with a site IOleObject,
//!   GetMiscStatus, IPersistStorage::Load(storage), SetClientSite, then
//!   a look for IOleLink; OleSave: GetClassID, the class written, Save;
//! - OleSaveToStream / OleLoadFromStream: the class then IPersistStream's
//!   Save(stream, TRUE) / Load;
//! - OleCreateFromData: the data object's formats (DATADIR_GET, 20 at a
//!   time): `Embedded Object` taken into the storage (GetDataHere) and
//!   loaded with a data object of its class; else `Embed Source`; else the
//!   data object's own IPersistStorage saved there; no such format
//!   DV_E_FORMATETC, only pictures OLE_E_STATIC;
//! - OleQueryCreateFromData: S_OK for `Embedded Object`, `Embed Source`,
//!   `FileName` or `FileNameW` (or a data object with IPersistStorage),
//!   OLE_S_STATIC for a picture (CF_METAFILEPICT, CF_DIB, CF_BITMAP,
//!   CF_ENHMETAFILE), else S_FALSE; OleQueryLinkFromData S_OK for
//!   `Link Source`, `FileName` or `FileNameW`;
//! - an object without IRunnableObject is running, is contained and locks
//!   (S_OK, TRUE).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use super::typeinfo::{call_method, read_ptr, write_ptr};
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const DV_E_FORMATETC: u64 = 0x8004_0064;
const DV_E_CLIPFORMAT: u64 = 0x8004_006A;
const OLE_E_STATIC: u64 = 0x8004_000B;
const OLE_S_STATIC: u64 = 0x0004_0001;
const REGDB_E_CLASSNOTREG: u64 = 0x8004_0154;
const OLEMISC_SETCLIENTSITEFIRST: u32 = 0x2_0000;
const OLERENDER_DRAW: u32 = 1;
const OLERENDER_FORMAT: u32 = 2;
const OLERENDER_ASIS: u32 = 3;
const TYMED_ISTORAGE: u32 = 8;

const fn iid(a: u8, b: u8) -> [u8; 16] {
    [a, b, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
const IID_IOLEOBJECT: [u8; 16] = iid(0x12, 1);
const IID_IPERSISTSTORAGE: [u8; 16] = iid(0x0A, 1);
const IID_IPERSISTSTREAM: [u8; 16] = iid(0x09, 1);
const IID_IDATAOBJECT: [u8; 16] = iid(0x0E, 1);
const IID_IRUNNABLEOBJECT: [u8; 16] = iid(0x26, 1);
const IID_IOLECACHE: [u8; 16] = iid(0x1E, 1);
const IID_IOLELINK: [u8; 16] = iid(0x1D, 1);
/// What OleCreateStaticFromData asks the data object for first.
const IID_STATIC_FIRST: [u8; 16] = [0xD3, 0x06, 0xA6, 0x65, 0x79, 0x11, 0x0B, 0x47, 0xAA, 0x38, 0x36, 0x5A, 0x22, 0xC3, 0xB3, 0xAC];

/// The objects OleNoteObjectVisible holds (CoLockObjectExternal's lock).
#[derive(Debug, Default)]
struct Visible(BTreeSet<u64>);

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "OleIsRunning" | "OleQueryCreateFromData" | "OleQueryLinkFromData" => 1,
        "OleSetContainedObject" | "OleNoteObjectVisible" | "OleSaveToStream" => 2,
        "OleLockRunning" | "OleSave" | "OleLoadFromStream" => 3,
        "OleLoad" => 4,
        "OleCreate" | "OleCreateFromData" | "OleCreateStaticFromData" | "OleCreateLinkFromData" | "OleCreateLinkToFile" => 7,
        "OleCreateFromFile" => 8,
        "OleCreateEx" => 12,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        // (clsid, iid, render, format, site, storage, &object)
        "OleCreate" => {
            let clsid = super::moniker::guid_at(memory, a[0]);
            // The leaves' controls (the WebBrowser control) first.
            if let Some(result) = crate::win32::dlls::registry::ole_create(ctx, &mut *memory, &clsid, a[1], a[4], a[6]) {
                return Some(u64::from(result));
            }
            create(ctx, memory, &clsid, a[1], a[2] as u32, a[3], a[4], a[5], a[6])
        }
        // (clsid, iid, flags, render, formats, &advf, formatetcs, sink,
        // &connections, site, storage, &object): as OleCreate, of the
        // first format.
        "OleCreateEx" => {
            let clsid = super::moniker::guid_at(memory, a[0]);
            let format = if a[4] != 0 { a[6] } else { 0 };
            create(ctx, memory, &clsid, a[1], a[3] as u32, format, a[9], a[10], a[11])
        }
        // (storage, iid, site, &object)
        "OleLoad" => {
            if a[0] == 0 || a[3] == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, a[3], 0);
            match load(ctx, memory, a[0], a[1], a[2]) {
                Ok(object) => {
                    if a[2] != 0 {
                        look_for_link(ctx, memory, object);
                    }
                    write_ptr(memory, a[3], object);
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        // (IPersistStorage, storage, same as loaded)
        "OleSave" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = match class_id(ctx, memory, a[0]) {
                Ok(clsid) => clsid,
                Err(hr) => return Some(hr),
            };
            let hr = super::olestg::set_class(ctx, memory, a[1], &clsid);
            if hr != S_OK {
                return Some(hr);
            }
            method(memory, a[0], 7, &[a[1], u64::from(a[2] as u32)])
        }
        // (IPersistStream, stream)
        "OleSaveToStream" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let clsid = match class_id(ctx, memory, a[0]) {
                Ok(clsid) => clsid,
                Err(hr) => return Some(hr),
            };
            let hr = super::olestg::write(ctx, memory, a[1], &clsid);
            if hr != S_OK {
                return Some(hr);
            }
            method(memory, a[0], 6, &[a[1], 1])
        }
        // (stream, iid, &object)
        "OleLoadFromStream" => {
            if a[0] == 0 || a[2] == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, a[2], 0);
            load_from_stream(ctx, memory, a[0], a[1], a[2])
        }
        "OleSetContainedObject" => runnable(ctx, memory, a[0], 7, &[u64::from(a[1] as u32)]).unwrap_or(S_OK),
        "OleLockRunning" => runnable(ctx, memory, a[0], 6, &[u64::from(a[1] as u32), u64::from(a[2] as u32)]).unwrap_or(S_OK),
        "OleIsRunning" => runnable(ctx, memory, a[0], 5, &[]).unwrap_or(1),
        // (object, visible): held while it is visible (CoLockObjectExternal).
        "OleNoteObjectVisible" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            let visible = a[1] as u32 != 0;
            let held = ctx.shared.borrow().ext.find::<Visible>().is_some_and(|v| v.0.contains(&a[0]));
            if visible && !held {
                let _ = call_method(memory, a[0], 1, &[]);
                ctx.shared.borrow_mut().ext.get_mut::<Visible>().0.insert(a[0]);
            } else if !visible && held {
                ctx.shared.borrow_mut().ext.get_mut::<Visible>().0.remove(&a[0]);
                let _ = call_method(memory, a[0], 2, &[]);
            }
            S_OK
        }
        "OleQueryCreateFromData" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            let found = offered(ctx, memory, a[0], &["Embedded Object", "Embed Source", "FileName", "FileNameW"]);
            if found.wanted.is_some() {
                return Some(S_OK);
            }
            if has(ctx, memory, a[0], &IID_IPERSISTSTORAGE) {
                S_OK
            } else if found.picture {
                OLE_S_STATIC
            } else {
                S_FALSE
            }
        }
        "OleQueryLinkFromData" => {
            if a[0] == 0 {
                return Some(E_INVALIDARG);
            }
            let found = offered(ctx, memory, a[0], &["Link Source", "FileName", "FileNameW"]);
            if found.wanted.is_some() {
                S_OK
            } else {
                S_FALSE
            }
        }
        // (data, iid, render, format, site, storage, &object)
        "OleCreateFromData" => {
            if a[0] == 0 || a[5] == 0 || a[6] == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, a[6], 0);
            match from_data(ctx, memory, a[0], a[1], a[2] as u32, a[4], a[5]) {
                Ok(object) => {
                    write_ptr(memory, a[6], object);
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        "OleCreateStaticFromData" => {
            if a[0] == 0 || a[6] == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, a[6], 0);
            static_from_data(ctx, memory, a[0])
        }
        // (data, ...): no link format, DV_E_FORMATETC; a link object is the
        // default handler's, which OTW has not.
        "OleCreateLinkFromData" => {
            if a[0] == 0 || a[6] == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, a[6], 0);
            let found = offered(ctx, memory, a[0], &["Link Source", "FileName", "FileNameW"]);
            if found.wanted.is_some() {
                E_NOTIMPL
            } else {
                DV_E_FORMATETC
            }
        }
        // (clsid, file, iid, render, format, site, storage, &object) and
        // (file, iid, render, format, site, storage, &object): a file that
        // is not there STG_E_FILENOTFOUND; one that is the packager's or a
        // link's, which OTW has not.
        "OleCreateFromFile" | "OleCreateLinkToFile" => {
            let (file, out) = if name == "OleCreateFromFile" { (a[1], a[7]) } else { (a[0], a[6]) };
            if file == 0 || out == 0 {
                return Some(E_INVALIDARG);
            }
            write_ptr(memory, out, 0);
            let path = super::guidstr::read_wide(memory, file);
            let host = crate::win32::crt::host_path_in(ctx, &crate::win32::crt::wide_path(&path));
            if host.is_some_and(|h| h.exists()) {
                E_NOTIMPL
            } else {
                super::olestg::STG_E_FILENOTFOUND
            }
        }
        _ => return None,
    })
}

fn method(memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> u64 {
    call_method(memory, object, slot, args).map_or(E_NOTIMPL, |hr| hr & 0xFFFF_FFFF)
}

fn release(memory: &mut dyn GuestMemory, object: u64) {
    if object != 0 {
        let _ = call_method(memory, object, 2, &[]);
    }
}

/// QueryInterface for `iid`: the interface, or the failure.
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> Result<u64, u64> {
    let at = super::moniker::guest_bytes(ctx, memory, &[iid.as_slice(), &[0; 8]].concat());
    if at == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let hr = method(memory, object, 0, &[at, at + 16]);
    let interface = read_ptr(memory, at + 16);
    super::moniker::free(ctx, at);
    if hr == S_OK && interface != 0 {
        Ok(interface)
    } else {
        Err(if hr == S_OK { E_NOINTERFACE } else { hr })
    }
}

fn has(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, iid: &[u8; 16]) -> bool {
    match query(ctx, memory, object, iid) {
        Ok(interface) => {
            release(memory, interface);
            true
        }
        Err(_) => false,
    }
}

/// IRunnableObject's method `slot` of `object`; None: it has none.
fn runnable(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> Option<u64> {
    if object == 0 {
        return Some(E_INVALIDARG);
    }
    let runnable = query(ctx, memory, object, &IID_IRUNNABLEOBJECT).ok()?;
    let hr = method(memory, runnable, slot, args);
    release(memory, runnable);
    Some(hr)
}

/// IPersist::GetClassID of an IPersistStorage or IPersistStream.
fn class_id(ctx: &ApiContext, memory: &mut dyn GuestMemory, persist: u64) -> Result<[u8; 16], u64> {
    let at = super::moniker::guest_bytes(ctx, memory, &[0; 16]);
    let hr = method(memory, persist, 3, &[at]);
    let clsid = super::moniker::guid_at(memory, at);
    super::moniker::free(ctx, at);
    if hr == S_OK {
        Ok(clsid)
    } else {
        Err(hr)
    }
}

/// CoCreateInstance(clsid, NULL, iid): the object, or the failure.
fn co_create(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], iid: u64) -> Result<u64, u64> {
    let out = super::moniker::guest_bytes(ctx, memory, &[0; 8]);
    let hr = if let Some(hr) = super::moniker::create_instance(ctx, memory, clsid, 0, iid, out) {
        hr
    } else if let Some(hr) = crate::win32::dlls::registry::create_instance(ctx, &mut *memory, clsid, 0, iid, out) {
        u64::from(hr)
    } else {
        u64::from(crate::win32::com::create_instance(ctx, memory, clsid, 0, iid, out))
    };
    let object = read_ptr(memory, out);
    super::moniker::free(ctx, out);
    if hr == S_OK && object != 0 {
        Ok(object)
    } else {
        Err(if hr == S_OK { E_NOINTERFACE } else { hr })
    }
}

/// A guest copy of an IID.
fn guest_iid(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8; 16]) -> u64 {
    super::moniker::guest_bytes(ctx, memory, iid)
}

/// The object's IOleObject: SetClientSite(site).
fn set_site(memory: &mut dyn GuestMemory, ole: u64, site: u64) {
    let _ = method(memory, ole, 3, &[site]);
}

/// IPersistStorage's `slot` (InitNew 5, Load 6) of the storage, then the
/// client site, in the order the object's MiscStatus asks for.
fn init(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, ole: Option<(u64, u32)>, site: u64, storage: u64, slot: u32) -> Result<(), u64> {
    let site_first = ole.is_some_and(|(_, misc)| misc & OLEMISC_SETCLIENTSITEFIRST != 0);
    if let (true, Some((ole, _))) = (site_first, ole) {
        set_site(memory, ole, site);
    }
    let persist = query(ctx, memory, object, &IID_IPERSISTSTORAGE)?;
    let hr = method(memory, persist, slot, &[storage]);
    release(memory, persist);
    if hr != S_OK {
        return Err(hr);
    }
    if let (false, Some((ole, _))) = (site_first, ole) {
        set_site(memory, ole, site);
    }
    Ok(())
}

/// With a client site: the object's IOleObject and its MiscStatus for
/// DVASPECT_CONTENT.
fn ole_and_misc(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, site: u64) -> Result<Option<(u64, u32)>, u64> {
    if site == 0 {
        return Ok(None);
    }
    let ole = query(ctx, memory, object, &IID_IOLEOBJECT)?;
    let at = super::moniker::guest_bytes(ctx, memory, &[0; 4]);
    let _ = method(memory, ole, 22, &[1, at]);
    let misc = memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    super::moniker::free(ctx, at);
    Ok(Some((ole, misc)))
}

#[allow(clippy::too_many_arguments)]
fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8; 16], iid: u64, render: u32, format: u64, site: u64, storage: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    if render > OLERENDER_ASIS || storage == 0 {
        return E_INVALIDARG;
    }
    let object = match co_create(ctx, memory, clsid, iid) {
        Ok(object) => object,
        Err(hr) => return hr,
    };
    let fail = |memory: &mut dyn GuestMemory, ole: Option<(u64, u32)>, hr: u64| {
        if let Some((ole, _)) = ole {
            release(memory, ole);
        }
        release(memory, object);
        hr
    };
    let ole = match ole_and_misc(ctx, memory, object, site) {
        Ok(ole) => ole,
        Err(hr) => return fail(memory, None, hr),
    };
    let hr = super::olestg::set_class(ctx, memory, storage, clsid);
    if hr != S_OK {
        return fail(memory, ole, hr);
    }
    if let Err(hr) = init(ctx, memory, object, ole, site, storage, 5) {
        return fail(memory, ole, hr);
    }
    if render == OLERENDER_DRAW || render == OLERENDER_FORMAT {
        if let Err(hr) = render_cache(ctx, memory, object, render, format) {
            return fail(memory, ole, hr);
        }
    }
    if let Some((ole, _)) = ole {
        release(memory, ole);
    }
    write_ptr(memory, out, object);
    S_OK
}

/// OLERENDER_DRAW and OLERENDER_FORMAT: the object run and its cache
/// given the format (ADVF_PRIMEFIRST).
fn render_cache(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, render: u32, format: u64) -> Result<(), u64> {
    if let Ok(runnable) = query(ctx, memory, object, &IID_IRUNNABLEOBJECT) {
        let _ = method(memory, runnable, 4, &[0]);
        release(memory, runnable);
    }
    let cache = match query(ctx, memory, object, &IID_IOLECACHE) {
        Ok(cache) => cache,
        Err(_) if render == OLERENDER_FORMAT => {
            // The formats the object renders: none it would give.
            if let Ok(data) = query(ctx, memory, object, &IID_IDATAOBJECT) {
                let at = super::moniker::guest_bytes(ctx, memory, &[0; 8]);
                let _ = method(memory, data, 8, &[3, at]);
                let formats = read_ptr(memory, at);
                release(memory, formats);
                super::moniker::free(ctx, at);
                release(memory, data);
            }
            if let Ok(ole) = query(ctx, memory, object, &IID_IOLEOBJECT) {
                let at = super::moniker::guest_bytes(ctx, memory, &[0; 16]);
                let _ = method(memory, ole, 15, &[at]);
                super::moniker::free(ctx, at);
                release(memory, ole);
            }
            if let Ok(ole) = query(ctx, memory, object, &IID_IOLEOBJECT) {
                let _ = method(memory, ole, 6, &[1]);
                release(memory, ole);
            }
            return Err(DV_E_CLIPFORMAT);
        }
        Err(_) => return Ok(()),
    };
    // FORMATETC: the one given, or DRAW's {0, NULL, DVASPECT_CONTENT, -1, 0}.
    let size = u64::from(memory.ptr_size());
    let length = 2 * size + 12;
    let mut bytes = vec![0u8; length as usize];
    if render == OLERENDER_FORMAT && format != 0 {
        bytes = memory.read_bytes_at(format, length as usize).unwrap_or(bytes);
    } else {
        let s = 2 * size as usize;
        bytes[s..s + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[s + 4..s + 8].copy_from_slice(&(-1i32).to_le_bytes());
    }
    let at = super::moniker::guest_bytes(ctx, memory, &[bytes.as_slice(), &[0; 4]].concat());
    let hr = method(memory, cache, 3, &[at, 2, at + length]);
    super::moniker::free(ctx, at);
    release(memory, cache);
    if hr & 0x8000_0000 != 0 {
        Err(hr)
    } else {
        Ok(())
    }
}

/// OleLoad without its look for IOleLink: the object (`iid`).
fn load(ctx: &ApiContext, memory: &mut dyn GuestMemory, storage: u64, iid: u64, site: u64) -> Result<u64, u64> {
    let clsid = super::olestg::class_of(ctx, memory, storage)?;
    if clsid == [0; 16] {
        return Err(REGDB_E_CLASSNOTREG);
    }
    let object = co_create(ctx, memory, &clsid, iid)?;
    let ole = match ole_and_misc(ctx, memory, object, site) {
        Ok(ole) => ole,
        Err(hr) => {
            release(memory, object);
            return Err(hr);
        }
    };
    let result = init(ctx, memory, object, ole, site, storage, 6);
    if let Some((ole, _)) = ole {
        release(memory, ole);
    }
    match result {
        Ok(()) => Ok(object),
        Err(hr) => {
            release(memory, object);
            Err(hr)
        }
    }
}

/// Whether the object is a link (asked as OleLoad asks; nothing comes of it).
fn look_for_link(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    let _ = has(ctx, memory, object, &IID_IOLELINK);
}

fn load_from_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, iid: u64, out: u64) -> u64 {
    let clsid = match super::olestg::read(ctx, memory, stream, 16) {
        Ok(bytes) if bytes.len() == 16 => {
            let mut clsid = [0u8; 16];
            clsid.copy_from_slice(&bytes);
            clsid
        }
        Ok(_) => return super::olestg::STG_E_READFAULT,
        Err(hr) => return hr,
    };
    let object = match co_create(ctx, memory, &clsid, iid) {
        Ok(object) => object,
        Err(hr) => return hr,
    };
    let persist = match query(ctx, memory, object, &IID_IPERSISTSTREAM) {
        Ok(persist) => persist,
        Err(hr) => {
            release(memory, object);
            return hr;
        }
    };
    let hr = method(memory, persist, 5, &[stream]);
    release(memory, persist);
    if hr != S_OK {
        release(memory, object);
        return hr;
    }
    // The interface asked for, of what was made.
    let hr = method(memory, object, 0, &[iid, out]);
    release(memory, object);
    hr
}

/// What a data object offers (its DATADIR_GET formats).
struct Offered {
    /// The first of the formats looked for.
    wanted: Option<String>,
    /// Whether a picture is among them.
    picture: bool,
}

/// A registered clipboard format's name.
fn format_name(ctx: &ApiContext, cf: u16) -> Option<String> {
    (cf >= 0xC000).then(|| ctx.shared.borrow().gui.atoms.get(usize::from(cf - 0xC000)).cloned()).flatten()
}

/// The data object's formats, 20 at a time until one of `wanted` (or no
/// more) is found.
fn offered(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64, wanted: &[&str]) -> Offered {
    let mut found = Offered { wanted: None, picture: false };
    let slot = super::moniker::guest_bytes(ctx, memory, &[0; 8]);
    let hr = method(memory, data, 8, &[1, slot]);
    let formats = read_ptr(memory, slot);
    super::moniker::free(ctx, slot);
    if hr & 0x8000_0000 != 0 || formats == 0 {
        return found;
    }
    let size = u64::from(memory.ptr_size());
    let item = if size == 8 { 32 } else { 20 };
    let buffer = super::moniker::guest_bytes(ctx, memory, &vec![0; (20 * item + 4) as usize]);
    'batches: loop {
        let fetched_at = buffer + 20 * item;
        let _ = memory.write_bytes_at(fetched_at, &[0; 4]);
        let _ = method(memory, formats, 3, &[20, buffer, fetched_at]);
        let fetched = memory.read_bytes_at(fetched_at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).min(20);
        if fetched == 0 {
            break;
        }
        for i in 0..u64::from(fetched) {
            let cf = memory.read_bytes_at(buffer + i * item, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
            // The target device each FORMATETC may bring, freed.
            let device = read_ptr(memory, buffer + i * item + size);
            if device != 0 {
                super::moniker::free(ctx, device);
            }
            if matches!(cf, 2 | 3 | 8 | 14) {
                found.picture = true;
            }
            if let Some(name) = format_name(ctx, cf) {
                if let Some(w) = wanted.iter().find(|w| w.eq_ignore_ascii_case(&name)) {
                    found.wanted = Some((*w).to_owned());
                    break 'batches;
                }
            }
        }
    }
    super::moniker::free(ctx, buffer);
    release(memory, formats);
    found
}

/// A FORMATETC of `cf` (no target device, DVASPECT_CONTENT, -1) in guest
/// memory, a STGMEDIUM after it.
fn formatetc(ctx: &ApiContext, memory: &mut dyn GuestMemory, cf: u16, tymed: u32) -> u64 {
    let size = memory.ptr_size() as usize;
    let mut bytes = vec![0u8; 2 * size + 12 + 3 * size];
    bytes[..2].copy_from_slice(&cf.to_le_bytes());
    bytes[2 * size..2 * size + 4].copy_from_slice(&1u32.to_le_bytes());
    bytes[2 * size + 4..2 * size + 8].copy_from_slice(&(-1i32).to_le_bytes());
    bytes[2 * size + 8..2 * size + 12].copy_from_slice(&tymed.to_le_bytes());
    super::moniker::guest_bytes(ctx, memory, &bytes)
}

fn registered(ctx: &ApiContext, name: &str) -> u16 {
    crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, name) as u16
}

/// IDataObject::GetDataHere(`cf`, the storage as TYMED_ISTORAGE).
fn data_here(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64, cf: u16, storage: u64) -> u64 {
    let format = formatetc(ctx, memory, cf, TYMED_ISTORAGE);
    let size = u64::from(memory.ptr_size());
    let medium = format + 2 * size + 12;
    let _ = memory.write_bytes_at(medium, &TYMED_ISTORAGE.to_le_bytes());
    write_ptr(memory, medium + size, storage);
    let hr = method(memory, data, 4, &[format, medium]);
    super::moniker::free(ctx, format);
    hr
}

fn from_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64, iid: u64, render: u32, site: u64, storage: u64) -> Result<u64, u64> {
    let found = offered(ctx, memory, data, &["Embedded Object", "Embed Source"]);
    if found.wanted.is_none() && !has(ctx, memory, data, &IID_IPERSISTSTORAGE) {
        return Err(if found.picture { OLE_E_STATIC } else { DV_E_FORMATETC });
    }
    // Embedded Object: the storage taken, a data object of its class
    // loaded from it alongside.
    let embedded = registered(ctx, "Embedded Object");
    let format = formatetc(ctx, memory, embedded, TYMED_ISTORAGE);
    let offers = method(memory, data, 5, &[format]);
    super::moniker::free(ctx, format);
    let mut cache = 0;
    if offers == S_OK {
        let hr = data_here(ctx, memory, data, embedded, storage);
        if hr != S_OK {
            return Err(hr);
        }
        let clsid = super::olestg::class_of(ctx, memory, storage)?;
        let wanted = guest_iid(ctx, memory, &IID_IDATAOBJECT);
        let made = co_create(ctx, memory, &clsid, wanted);
        super::moniker::free(ctx, wanted);
        if let Ok(made) = made {
            if let Ok(persist) = query(ctx, memory, made, &IID_IPERSISTSTORAGE) {
                let _ = method(memory, persist, 6, &[storage]);
                release(memory, persist);
            }
            cache = made;
        }
    } else if data_here(ctx, memory, data, registered(ctx, "Embed Source"), storage) != S_OK {
        // The data object itself, saved into the storage.
        let persist = query(ctx, memory, data, &IID_IPERSISTSTORAGE)?;
        let saved = class_id(ctx, memory, persist).and_then(|clsid| {
            let hr = super::olestg::set_class(ctx, memory, storage, &clsid);
            let hr = if hr == S_OK { method(memory, persist, 7, &[storage, 0]) } else { hr };
            if hr == S_OK {
                let _ = method(memory, persist, 8, &[0]);
                Ok(())
            } else {
                Err(hr)
            }
        });
        release(memory, persist);
        saved?;
    }
    let object = match load(ctx, memory, storage, iid, site) {
        Ok(object) => object,
        Err(hr) => {
            release(memory, cache);
            return Err(hr);
        }
    };
    if let Ok(ole) = query(ctx, memory, object, &IID_IOLEOBJECT) {
        let at = super::moniker::guest_bytes(ctx, memory, &[0; 16]);
        let _ = method(memory, ole, 15, &[at]);
        super::moniker::free(ctx, at);
        release(memory, ole);
    }
    if render == OLERENDER_DRAW {
        if let Ok(ole_cache) = query(ctx, memory, object, &IID_IOLECACHE) {
            release(memory, ole_cache);
        }
    }
    look_for_link(ctx, memory, object);
    if cache != 0 {
        look_for_link(ctx, memory, cache);
        release(memory, cache);
    }
    Ok(object)
}

/// OleCreateStaticFromData: the first picture the data object gives
/// (enhanced metafile, metafile, DIB, bitmap), else DV_E_CLIPFORMAT; a
/// static object of it OTW does not make.
fn static_from_data(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64) -> u64 {
    if let Ok(first) = query(ctx, memory, data, &IID_STATIC_FIRST) {
        release(memory, first);
    }
    for (cf, tymed) in [(14u16, 64u32), (3, 32), (8, 1), (2, 16)] {
        let format = formatetc(ctx, memory, cf, tymed);
        let hr = method(memory, data, 5, &[format]);
        if hr == S_OK {
            let size = u64::from(memory.ptr_size());
            let medium = format + 2 * size + 12;
            let hr = method(memory, data, 3, &[format, medium]);
            super::moniker::free(ctx, format);
            return if hr == S_OK { E_NOTIMPL } else { hr };
        }
        super::moniker::free(ctx, format);
    }
    DV_E_CLIPFORMAT
}

#[cfg(test)]
#[path = "oleobj_tests.rs"]
mod tests;
