//! CRYPT32's stores holding certificates (#1610): memory and system stores
//! (`crypt` opens them) that a program adds certificates to
//! (CertCreateCertificateContext, CertAddEncodedCertificateToStore,
//! CertAddCertificateContextToStore, CertAddCertificateLinkToStore),
//! enumerates, searches, deletes from and saves (CertSaveStore, as a
//! serialized store or a PKCS #7, to memory, a file handle or a file name);
//! and CryptHashPublicKeyInfo. As measured on Windows
//! (`scripts/windows-oracle/chain1610.c`): a store gives its newest
//! certificate first; a context made by CertCreateCertificateContext is in
//! a store of its own that enumerates nothing; a certificate added with a
//! disposition other than CERT_STORE_ADD_ALWAYS has its SHA-1 hash computed
//! (to look for a copy), which a serialized store then keeps as a property;
//! a link shares its certificate's properties.
//!
//! A store's contexts stay where they are as long as the process runs
//! (programs keep a duplicated context after closing its store).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};

use super::fail;
use super::wintrust::{self, cert_context, context_certificate, own, place, F};
use crate::win32::trust::{der, pkcs7::Certificate};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_MORE_DATA: u32 = 234;
const E_INVALIDARG: u32 = 0x8007_0057;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;
const CRYPT_E_EXISTS: u32 = 0x8009_2005;
/// CRYPT_E_ASN1_EOD: what CertCreateCertificateContext says of bytes that
/// are no certificate, empty ones too.
const CRYPT_E_ASN1_EOD: u32 = 0x8009_3102;
const NTE_BAD_ALGID: u32 = 0x8009_0008;
const X509_ASN_ENCODING: u32 = 1;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CertDeleteCertificateFromStore" => 1,
        "CertRemoveStoreFromCollection" => 2,
        "CertCreateCertificateContext" => 3,
        "CertAddCertificateContextToStore" | "CertAddCertificateLinkToStore" | "CertAddStoreToCollection" => 4,
        "CertAddEncodedCertificateToStore" | "CertSaveStore" | "CertFindCertificateInStore" => 6,
        "CryptHashPublicKeyInfo" => 7,
        _ => return None,
    })
}

/// A certificate, with what it carries: shared by a store's entry and its
/// links.
#[derive(Debug, Default)]
struct Object {
    der: Vec<u8>,
    /// Its SHA-1 hash was computed (CERT_SHA1_HASH_PROP_ID is set).
    hashed: bool,
}

/// What the process holds of these stores.
#[derive(Debug, Default)]
pub struct State {
    objects: Vec<Object>,
    /// A store's certificates (objects), newest first.
    stores: HashMap<u32, Vec<usize>>,
    /// Contexts handed out: address to (store, object).
    contexts: HashMap<u32, (u32, usize)>,
    /// The context of a store's certificate.
    made: HashMap<(u32, usize), u32>,
    /// The roots' objects, shared by every ROOT store opened.
    roots: Vec<usize>,
    /// The ROOT stores open.
    root_stores: HashSet<u32>,
    /// The usages the ROOT store gives a root's object (its
    /// CERT_ENHKEY_USAGE_PROP_ID until a program changes it, #1685).
    root_usages: HashMap<usize, Vec<Vec<u8>>>,
    /// The registry key a system store keeps what is added to it in (#1718).
    kept: HashMap<u32, String>,
    /// A collection's stores in the order they were added, each with
    /// whether what is added to the collection goes to it
    /// (CERT_PHYSICAL_STORE_ADD_ENABLE_FLAG), #2220.
    members: HashMap<u32, Vec<(u32, bool)>>,
    /// What a collection lists of its stores'.
    borrowed: HashMap<u32, Vec<usize>>,
}

/// `collection` lists what its stores list now, after what it has itself.
fn rebuild(state: &mut State, collection: u32) {
    let old = state.borrowed.remove(&collection).unwrap_or_default();
    let mut list = state.stores.get(&collection).cloned().unwrap_or_default();
    list.retain(|object| !old.contains(object));
    let mut borrowed: Vec<usize> = Vec::new();
    for &(member, _) in state.members.get(&collection).into_iter().flatten() {
        for &object in state.stores.get(&member).into_iter().flatten() {
            if !list.contains(&object) && !borrowed.contains(&object) {
                borrowed.push(object);
            }
        }
    }
    list.extend(borrowed.iter().copied());
    state.stores.insert(collection, list);
    state.borrowed.insert(collection, borrowed);
}

/// What `store` lists changed: the collections it is in (and those they
/// are in) list it as it is now. As measured on Windows (windows-oracle
/// `cert2220.c`, the `collection` lines): a collection shows what its
/// stores hold at the time it is asked, a certificate added to or deleted
/// from one of them later too.
fn refresh(ctx: &ApiContext, store: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    if state.members.is_empty() {
        return;
    }
    let mut changed = vec![store];
    // (Bounded: a collection put in itself goes round no further.)
    for _ in 0..64 {
        let Some(store) = changed.pop() else { break };
        let collections: Vec<u32> = state.members.iter().filter(|(_, members)| members.iter().any(|&(s, _)| s == store)).map(|(&c, _)| c).collect();
        for collection in collections {
            rebuild(state, collection);
            changed.push(collection);
        }
    }
}

/// Where a certificate added to `store` goes: None for a store that is
/// no collection (itself); for a collection the first of its stores added
/// for adding, if any.
fn adding_store(ctx: &ApiContext, store: u32, depth: u32) -> Option<Option<u32>> {
    let members = ctx.shared.borrow().ext.get::<State>().members.get(&store).cloned()?;
    if depth > 8 {
        return Some(None);
    }
    Some(members.into_iter().filter(|&(_, adding)| adding).find_map(|(member, _)| match adding_store(ctx, member, depth + 1) {
        None => Some(member),
        Some(inner) => inner,
    }))
}

/// The stores that hold `object` themselves: `store`, or for a collection
/// those of its stores (and of theirs) that do.
fn holders(ctx: &ApiContext, store: u32, object: usize, depth: u32, out: &mut Vec<u32>) {
    let members = ctx.shared.borrow().ext.get::<State>().members.get(&store).cloned();
    match members {
        Some(members) if depth <= 8 => {
            for (member, _) in members {
                holders(ctx, member, object, depth + 1, out);
            }
        }
        _ => {
            if ctx.shared.borrow().ext.get::<State>().stores.get(&store).is_some_and(|list| list.contains(&object)) && !out.contains(&store) {
                out.push(store);
            }
        }
    }
}

/// Put the certificates a system store's registry key holds in `store`
/// (after what it has), and keep what is added to or deleted from it there
/// (`certreg`, #1718). A store handle holds what was there when it was
/// opened and what it changed itself (round r1718: a handle opened before
/// another one added a root does not list it).
pub fn keep_in(ctx: &ApiContext, store: u32, key: Option<String>, held: Vec<(Vec<u8>, Vec<(u32, Vec<u8>)>)>) {
    let mut loaded = Vec::new();
    {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        for (der, properties) in held {
            let list = state.stores.entry(store).or_default();
            if list.iter().any(|&o| state.objects[o].der == der) {
                continue;
            }
            state.objects.push(Object { der, hashed: true });
            let object = state.objects.len() - 1;
            state.stores.entry(store).or_default().push(object);
            loaded.push((object, properties));
        }
        state.stores.entry(store).or_default();
        if let Some(key) = key {
            state.kept.insert(store, key);
        }
    }
    // The Blob's properties, in its order (round r1746: one read later is
    // enumerated first); no key handle is kept there.
    for (object, properties) in loaded {
        for (id, data) in properties {
            if !matches!(id, 1 | 5 | 78) {
                super::certprops::load(ctx, object, id, data);
            }
        }
    }
}

/// Write `object` again to the registry stores it is in, with the
/// properties its `Blob` keeps (`certprops::persisted`).
pub fn persist(ctx: &ApiContext, object: usize) {
    let kept: Vec<(String, Vec<u8>)> = {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<State>();
        state.kept.iter().filter(|(store, _)| state.stores.get(*store).is_some_and(|l| l.contains(&object))).map(|(_, key)| (key.clone(), state.objects[object].der.clone())).collect()
    };
    if kept.is_empty() {
        return;
    }
    let properties = super::certprops::persisted(ctx, object);
    for (key, der) in kept {
        super::certreg::add_with(&key, &der, &properties);
    }
    // The registry written, the last error is 0 (round r1746).
    super::set_error(ctx, 0);
}

/// CertControlStore's resynchronisation of a system store kept in the
/// registry (#2132): it holds what its key holds now. (ROOT, which takes
/// in the roots and the machine's, stays as it is.)
pub fn resync(ctx: &ApiContext, store: u32) {
    let Some(key) = kept_key(ctx, store) else { return };
    if ctx.shared.borrow().ext.get::<State>().root_stores.contains(&store) {
        return;
    }
    let held = super::certreg::entries(&key);
    {
        // What the key still holds stays the certificate it was (its
        // contexts and properties with it); the rest goes.
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        let mut list = state.stores.remove(&store).unwrap_or_default();
        list.retain(|&object| held.iter().any(|(der, _)| *der == state.objects[object].der));
        state.stores.insert(store, list);
    }
    keep_in(ctx, store, Some(key), held);
    refresh(ctx, store);
}

fn kept_key(ctx: &ApiContext, store: u32) -> Option<String> {
    ctx.shared.borrow().ext.get::<State>().kept.get(&store).cloned()
}

/// Open a store of the process's own (as `crypt` opens a memory store).
pub fn new_store(ctx: &ApiContext) -> u32 {
    let store = super::alloc(ctx, 16);
    ctx.shared.borrow_mut().nt6.stores.insert(store);
    store
}

/// A memory store of `certificates` with their properties (those of one
/// oldest first), each added after the one before it: the last is
/// enumerated first (PFXImportCertStore, #2634).
pub fn store_of(ctx: &ApiContext, certificates: Vec<(Vec<u8>, Vec<(u32, Vec<u8>)>)>) -> u32 {
    let store = new_store(ctx);
    ctx.shared.borrow_mut().ext.get_mut::<State>().stores.insert(store, Vec::new());
    for (der, properties) in certificates {
        let object = new_object(ctx, der, false);
        ctx.shared.borrow_mut().ext.get_mut::<State>().stores.entry(store).or_default().insert(0, object);
        for (id, data) in properties {
            super::certprops::load(ctx, object, id, data);
        }
    }
    store
}

/// Open a ROOT system store (#1655): the roots OTW's chains end at
/// (Mozilla's, the code-signing ones, the extra files'), as Windows' ROOT
/// store holds the roots its chains end at (chain1610 round r1655).
pub fn open_roots(ctx: &ApiContext) -> u32 {
    let store = new_store(ctx);
    let roots = crate::win32::trust::chain::Roots::system();
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    let mut list = Vec::with_capacity(roots.certificates.len());
    for (index, der) in roots.certificates.into_iter().enumerate() {
        let object = match state.roots.iter().copied().find(|&o| state.objects[o].der == der) {
            Some(object) => object,
            None => {
                state.objects.push(Object { der, hashed: false });
                let object = state.objects.len() - 1;
                state.roots.push(object);
                if let Some(usages) = roots.usages.get(index).cloned().flatten() {
                    state.root_usages.insert(object, usages);
                }
                object
            }
        };
        list.push(object);
    }
    state.stores.insert(store, list);
    state.root_stores.insert(store);
    store
}

/// The usages the ROOT store gives `object` (a root of it) until a program
/// changes them: None for any.
pub fn default_usages(ctx: &ApiContext, object: usize) -> Option<Vec<Vec<u8>>> {
    ctx.shared.borrow().ext.get::<State>().root_usages.get(&object).cloned()
}

/// The certificates of `store` (this module's) with their objects.
pub fn objects(ctx: &ApiContext, store: u32) -> Vec<(Vec<u8>, usize)> {
    let shared = ctx.shared.borrow();
    let state = shared.ext.get::<State>();
    state.stores.get(&store).map(|list| list.iter().map(|&o| (state.objects[o].der.clone(), o)).collect()).unwrap_or_default()
}

/// The objects of the ROOT stores open (a program may have added to
/// them), each once.
pub fn root_objects(ctx: &ApiContext) -> Vec<usize> {
    let shared = ctx.shared.borrow();
    let state = shared.ext.get::<State>();
    let mut out: Vec<usize> = Vec::new();
    for store in &state.root_stores {
        for &object in state.stores.get(store).into_iter().flatten() {
            if !out.contains(&object) {
                out.push(object);
            }
        }
    }
    out
}

/// The certificate of `object`.
pub fn object_der(ctx: &ApiContext, object: usize) -> Vec<u8> {
    ctx.shared.borrow().ext.get::<State>().objects.get(object).map(|o| o.der.clone()).unwrap_or_default()
}

/// The certificates of `store`, newest first: this module's, or a store
/// CryptQueryObject made.
pub fn certificates(ctx: &ApiContext, store: u32) -> Vec<Vec<u8>> {
    if let Some(certificates) = wintrust::store_certificates(ctx, store) {
        return certificates;
    }
    let shared = ctx.shared.borrow();
    let state = shared.ext.get::<State>();
    state.stores.get(&store).map(|list| list.iter().map(|&o| state.objects[o].der.clone()).collect()).unwrap_or_default()
}

/// Whether this module holds `store`'s certificates.
pub fn holds(ctx: &ApiContext, store: u32) -> bool {
    ctx.shared.borrow().ext.get::<State>().stores.contains_key(&store)
}

/// The context of object `object` in `store`: made once.
pub fn context(ctx: &ApiContext, memory: &mut dyn GuestMemory, store: u32, object: usize) -> u32 {
    if let Some(&at) = ctx.shared.borrow().ext.get::<State>().made.get(&(store, object)) {
        return at;
    }
    let der = ctx.shared.borrow().ext.get::<State>().objects[object].der.clone();
    let at = place(ctx, memory, |b| cert_context(b, &der, store));
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.made.insert((store, object), at);
    state.contexts.insert(at, (store, object));
    at
}

fn new_object(ctx: &ApiContext, der: Vec<u8>, hashed: bool) -> usize {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.objects.push(Object { der, hashed });
    state.objects.len() - 1
}

/// The object behind a context: this module's, else a new one (of a
/// CERT_CONTEXT the program made, read at its whole address).
fn object_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u64) -> Option<usize> {
    if let Some(&(_, object)) = ctx.shared.borrow().ext.get::<State>().contexts.get(&own(context)) {
        return Some(object);
    }
    let der = context_certificate(memory, context);
    Certificate::parse(&der)?;
    Some(new_object(ctx, der, false))
}

/// A context of `der` in `store` (CertGetCertificateChain's elements): the
/// store's own if it holds that certificate, else one added to it.
pub fn context_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, store: u32, der: &[u8]) -> u32 {
    let found = {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<State>();
        state.stores.get(&store).and_then(|list| list.iter().copied().find(|&o| state.objects[o].der == der))
    };
    let object = found.unwrap_or_else(|| {
        let object = new_object(ctx, der.to_vec(), false);
        ctx.shared.borrow_mut().ext.get_mut::<State>().stores.entry(store).or_default().insert(0, object);
        refresh(ctx, store);
        object
    });
    context(ctx, memory, store, object)
}

const ADD_NEW: u32 = 1;
const ADD_USE_EXISTING: u32 = 2;
const ADD_REPLACE_EXISTING: u32 = 3;
const ADD_ALWAYS: u32 = 4;
const ADD_REPLACE_EXISTING_INHERIT_PROPERTIES: u32 = 5;
const ADD_NEWER: u32 = 6;
const ADD_NEWER_INHERIT_PROPERTIES: u32 = 7;

/// Add `object` (a copy, or a link: the same object) to `store` with
/// `disposition`; write its context to `out`.
fn add(ctx: &ApiContext, memory: &mut dyn GuestMemory, store: u32, object: usize, disposition: u32, out: u64) -> u64 {
    if store == 0 || !(ADD_NEW..=ADD_NEWER_INHERIT_PROPERTIES).contains(&disposition) {
        return fail(ctx, E_INVALIDARG);
    }
    // A collection keeps nothing itself (`cert2220.c`): what is added to
    // it goes to the first of its stores added for adding, and shows
    // through the collection; with none, FALSE and CRYPT_E_NOT_FOUND
    // (the last error a success leaves too).
    let shown = store;
    let store = match adding_store(ctx, store, 0) {
        None => store,
        Some(None) => return fail(ctx, CRYPT_E_NOT_FOUND),
        Some(Some(member)) => {
            super::set_error(ctx, CRYPT_E_NOT_FOUND);
            member
        }
    };
    let (existing, der) = {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<State>();
        let der = state.objects[object].der.clone();
        let existing = state.stores.get(&store).and_then(|list| list.iter().position(|&o| state.objects[o].der == der));
        (existing, der)
    };
    if disposition != ADD_ALWAYS {
        // Looking for a copy hashed it.
        ctx.shared.borrow_mut().ext.get_mut::<State>().objects[object].hashed = true;
    }
    let newer = |old: usize| {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<State>();
        let old = state.stores[&store][old];
        let time = |d: &[u8]| Certificate::parse(d).map_or(0, |c| c.not_before);
        time(&der) > time(&state.objects[old].der)
    };
    let mut replace = None;
    if let Some(index) = existing {
        match disposition {
            ADD_NEW => return fail(ctx, CRYPT_E_EXISTS),
            ADD_USE_EXISTING => {
                let old = ctx.shared.borrow().ext.get::<State>().stores[&store][index];
                if out != 0 {
                    let at = context(ctx, memory, shown, old);
                    let _ = memory.write_ptr_at(out, u64::from(at));
                }
                return 1;
            }
            ADD_NEWER | ADD_NEWER_INHERIT_PROPERTIES if !newer(index) => return fail(ctx, CRYPT_E_EXISTS),
            ADD_REPLACE_EXISTING | ADD_REPLACE_EXISTING_INHERIT_PROPERTIES | ADD_NEWER | ADD_NEWER_INHERIT_PROPERTIES => replace = Some(index),
            _ => {} // ADD_ALWAYS
        }
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let list = shared.ext.get_mut::<State>().stores.entry(store).or_default();
        if let Some(index) = replace {
            list.remove(index);
        }
        list.insert(0, object);
    }
    if let Some(key) = kept_key(ctx, store) {
        super::certreg::add_with(&key, &der, &super::certprops::persisted(ctx, object));
    }
    refresh(ctx, store);
    if out != 0 {
        let at = context(ctx, memory, shown, object);
        let _ = memory.write_ptr_at(out, u64::from(at));
    }
    1
}

/// The index after `previous`'s certificate in `store`'s list (0 for none).
fn after(ctx: &ApiContext, store: u32, previous: u32) -> Option<usize> {
    if previous == 0 {
        return Some(0);
    }
    let shared = ctx.shared.borrow();
    let state = shared.ext.get::<State>();
    let &(in_store, object) = state.contexts.get(&previous)?;
    let list = state.stores.get(&store)?;
    (in_store == store).then(|| list.iter().position(|&o| o == object).map(|i| i + 1)).flatten()
}

/// CertEnumCertificatesInStore(store, previous) on this module's stores.
pub fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, store: u32, previous: u32) -> u64 {
    if previous == 0 {
        super::certctl::before_read(ctx, store);
    }
    let next = after(ctx, store, previous).and_then(|i| ctx.shared.borrow().ext.get::<State>().stores.get(&store).and_then(|l| l.get(i).copied()));
    match next {
        Some(object) => u64::from(context(ctx, memory, store, object)),
        None => fail(ctx, CRYPT_E_NOT_FOUND),
    }
}

const CERT_FIND_EXISTING: u32 = 0xD_0000;

/// CertFindCertificateInStore(store, encoding, flags, type, parameter, previous).
fn find(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (store, kind, parameter) = (own(a[0]), a[3] as u32, a[4]);
    if a[5] == 0 {
        super::certctl::before_read(ctx, store);
    }
    let start = after(ctx, store, own(a[5])).unwrap_or(usize::MAX);
    let list = ctx.shared.borrow().ext.get::<State>().stores.get(&store).cloned().unwrap_or_default();
    let wanted = (kind == CERT_FIND_EXISTING).then(|| context_certificate(memory, parameter));
    for object in list.into_iter().skip(start) {
        let der = ctx.shared.borrow().ext.get::<State>().objects[object].der.clone();
        let Some(certificate) = Certificate::parse(&der) else { continue };
        let found = match &wanted {
            Some(wanted) => Some(*wanted == der),
            None => wintrust::found(memory, &certificate, kind, parameter),
        };
        match found {
            Some(true) => return u64::from(context(ctx, memory, store, object)),
            Some(false) => {}
            None => return fail(ctx, E_INVALIDARG),
        }
    }
    fail(ctx, CRYPT_E_NOT_FOUND)
}

// ── Saving ──

/// CERT_STORE_SAVE_AS_STORE: the serialized store, as Windows writes it:
/// a header, each certificate's properties then the certificate itself
/// (CERT_CERT_PROP_ID), and an empty element at the end.
pub fn serialized(certificates: &[(&[u8], bool)]) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0];
    out.extend_from_slice(b"CERT");
    let element = |out: &mut Vec<u8>, id: u32, encoding: u32, data: &[u8]| {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&encoding.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    };
    for &(der, hashed) in certificates {
        if hashed {
            element(&mut out, 3, 1, &crate::win32::hash::sha1(der)); // CERT_SHA1_HASH_PROP_ID
        }
        element(&mut out, 0x20, 1, der); // CERT_CERT_PROP_ID
    }
    element(&mut out, 0, 0, &[]);
    out
}

/// CERT_STORE_SAVE_AS_PKCS7: a SignedData with no content and no signer,
/// the certificates in the store's order.
pub fn pkcs7(certificates: &[&[u8]]) -> Vec<u8> {
    const SIGNED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];
    const DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01];
    let mut signed = der::encode(der::INTEGER, &[1]);
    signed.extend(der::encode(der::SET, &[]));
    signed.extend(der::encode(der::SEQUENCE, &der::encode(der::OID, DATA)));
    if !certificates.is_empty() {
        signed.extend(der::encode(der::context(0), &certificates.concat()));
    }
    signed.extend(der::encode(der::SET, &[]));
    let mut info = der::encode(der::OID, SIGNED_DATA);
    info.extend(der::encode(der::context(0), &der::encode(der::SEQUENCE, &signed)));
    der::encode(der::SEQUENCE, &info)
}

const SAVE_AS_STORE: u32 = 1;
const SAVE_AS_PKCS7: u32 = 2;
const SAVE_TO_FILE: u32 = 1;
const SAVE_TO_MEMORY: u32 = 2;
/// After CERT_STORE_SAVE_TO_FILENAME_A (3).
const SAVE_TO_FILENAME_W: u32 = 4;

/// Write `bytes` to the file `handle` through KERNEL32.
fn write_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, bytes: &[u8]) -> bool {
    let buffer = super::alloc(ctx, bytes.len() as u32 + 8);
    if buffer == 0 {
        return false;
    }
    let _ = memory.write_bytes(buffer + 8, bytes);
    let ok = super::win32(ctx, memory, "KERNEL32.dll", "WriteFile", &[handle, buffer + 8, bytes.len() as u32, buffer, 0]) != 0;
    ctx.shared.borrow_mut().heap.free(buffer);
    ok
}

/// CertSaveStore(store, encoding, save as, save to, where, flags).
fn save(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (store, kind, to, target) = (own(a[0]), a[2] as u32, a[3] as u32, a[4]);
    if !matches!(kind, SAVE_AS_STORE | SAVE_AS_PKCS7) || !(SAVE_TO_FILE..=SAVE_TO_FILENAME_W).contains(&to) {
        return fail(ctx, E_INVALIDARG);
    }
    let entries: Vec<(Vec<u8>, bool)> = {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<State>();
        match state.stores.get(&store) {
            Some(list) => list.iter().map(|&o| (state.objects[o].der.clone(), state.objects[o].hashed)).collect(),
            None => wintrust::store_certificates(ctx, store).unwrap_or_default().into_iter().map(|d| (d, false)).collect(),
        }
    };
    let bytes = if kind == SAVE_AS_STORE {
        serialized(&entries.iter().map(|(d, h)| (d.as_slice(), *h)).collect::<Vec<_>>())
    } else {
        pkcs7(&entries.iter().map(|(d, _)| d.as_slice()).collect::<Vec<_>>())
    };
    match to {
        // A CRYPT_DATA_BLOB: cbData, then pbData at the pointer's
        // alignment, each whole.
        SAVE_TO_MEMORY => {
            let pointer_size = u64::from(memory.ptr_size());
            let data = memory.read_ptr_at(target + pointer_size).unwrap_or(0);
            if data == 0 {
                // The size a PKCS #7 is asked for is 4 more than it takes.
                let size = bytes.len() as u32 + if kind == SAVE_AS_PKCS7 { 4 } else { 0 };
                let _ = memory.write_u32_at(target, size);
                return 1;
            }
            let room = memory.read_u32_at(target).unwrap_or(0) as usize;
            let _ = memory.write_u32_at(target, bytes.len() as u32);
            if room < bytes.len() {
                return fail(ctx, ERROR_MORE_DATA);
            }
            let _ = memory.write_bytes_at(data, &bytes);
            1
        }
        // A file handle: one of OTW's.
        SAVE_TO_FILE => u64::from(write_handle(ctx, memory, own(target), &bytes)),
        _ => {
            let function = if to == SAVE_TO_FILENAME_W { "CreateFileW" } else { "CreateFileA" };
            // GENERIC_WRITE, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL: the
            // program's name whole in OTW's own call (#2066, #2157).
            let whole = [target, 0x4000_0000, 0, 0, 2, 0x80, 0];
            let narrow: Vec<u32> = whole.iter().map(|&v| v as u32).collect();
            let handle = crate::win32::x64::as_call(ctx, &whole, || super::win32(ctx, memory, "KERNEL32.dll", function, &narrow));
            if handle == u32::MAX {
                return 0; // CreateFile's error
            }
            let ok = write_handle(ctx, memory, handle, &bytes);
            super::win32(ctx, memory, "KERNEL32.dll", "CloseHandle", &[handle]);
            u64::from(ok)
        }
    }
}

// ── CryptHashPublicKeyInfo ──

/// CERT_PUBLIC_KEY_INFO: Algorithm (pszObjId, Parameters), PublicKey
/// (cbData, pbData, cUnusedBits).
const PUBLIC_KEY_INFO: &[F] = &[F::P, F::D, F::P, F::D, F::P, F::D];

fn read_bytes(memory: &mut dyn GuestMemory, size: u32, at: u64) -> Vec<u8> {
    if at == 0 || size > 0x10_0000 {
        return Vec::new();
    }
    memory.read_bytes_at(at, size as usize).unwrap_or_default()
}

/// A CERT_PUBLIC_KEY_INFO encoded as a SubjectPublicKeyInfo: its
/// pointers read whole (#2157), its counts as DWORDs.
pub fn encode_public_key_info(memory: &mut dyn GuestMemory, info: u64) -> Option<Vec<u8>> {
    let dword = |memory: &mut dyn GuestMemory, i: usize| wintrust::dword_field(memory, info, PUBLIC_KEY_INFO, i);
    let pointer = |memory: &mut dyn GuestMemory, i: usize| wintrust::pointer_field(memory, info, PUBLIC_KEY_INFO, i);
    let oid_at = pointer(memory, 0);
    let oid_text = super::read_text_at(memory, oid_at, false);
    let oid = der::oid_bytes(&oid_text)?;
    let (parameters_size, parameters_at) = (dword(memory, 1), pointer(memory, 2));
    let parameters = read_bytes(memory, parameters_size, parameters_at);
    let (key_size, key_at, unused) = (dword(memory, 3), pointer(memory, 4), dword(memory, 5));
    let key = read_bytes(memory, key_size, key_at);
    let mut algorithm = der::encode(der::OID, &oid);
    algorithm.extend(parameters);
    let mut bits = vec![unused as u8];
    bits.extend(key);
    let mut spki = der::encode(der::SEQUENCE, &algorithm);
    spki.extend(der::encode(der::BIT_STRING, &bits));
    Some(der::encode(der::SEQUENCE, &spki))
}

/// The hash of `data` with an ALG_ID (0: MD5, as Windows takes it).
pub fn digest(algorithm: u32, data: &[u8]) -> Option<Vec<u8>> {
    use crate::win32::trust::pkcs7::Hash;
    Some(match algorithm {
        0 | 0x8003 => {
            let mut md5 = crate::win32::hash::Md5::default();
            md5.update(data);
            md5.finish().to_vec()
        }
        0x8004 => Hash::Sha1.digest(data),
        0x800C => Hash::Sha256.digest(data),
        0x800D => Hash::Sha384.digest(data),
        0x800E => Hash::Sha512.digest(data),
        _ => return None,
    })
}

/// CryptHashPublicKeyInfo(provider, algorithm, flags, encoding, info, out, &size).
fn hash_public_key_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (size_at, out) = (a[6], a[5]);
    if a[3] as u32 & 0xFFFF != X509_ASN_ENCODING {
        // No encoder for it is installed.
        let _ = memory.write_u32_at(size_at, 0);
        return fail(ctx, ERROR_FILE_NOT_FOUND);
    }
    let Some(encoded) = encode_public_key_info(memory, a[4]) else { return fail(ctx, E_INVALIDARG) };
    let Some(hash) = digest(a[1] as u32, &encoded) else { return fail(ctx, NTE_BAD_ALGID) };
    let room = memory.read_u32_at(size_at).unwrap_or(0) as usize;
    let _ = memory.write_u32_at(size_at, hash.len() as u32);
    if out == 0 {
        return 1;
    }
    if room < hash.len() {
        return fail(ctx, ERROR_MORE_DATA);
    }
    let _ = memory.write_bytes_at(out, &hash);
    1
}

/// The functions take a 64-bit program's pointers whole (#2157): its
/// certificates' bytes, structures and outs may be above 4 GiB; stores
/// and contexts OTW made are its own blocks, below.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let a = args;
    Some(match name {
        // (encoding, bytes, size): in a store of its own, which enumerates
        // nothing.
        "CertCreateCertificateContext" => {
            if a[0] as u32 & 0xFFFF != X509_ASN_ENCODING {
                return Some(fail(ctx, E_INVALIDARG));
            }
            let der = read_bytes(memory, a[2] as u32, a[1]);
            if der.is_empty() || Certificate::parse(&der).is_none() {
                return Some(fail(ctx, CRYPT_E_ASN1_EOD));
            }
            let store = new_store(ctx);
            let object = new_object(ctx, der, false);
            u64::from(context(ctx, memory, store, object))
        }
        // (store, encoding, bytes, size, disposition, &context)
        "CertAddEncodedCertificateToStore" => {
            if a[1] as u32 & 0xFFFF != X509_ASN_ENCODING {
                return Some(fail(ctx, E_INVALIDARG));
            }
            let der = read_bytes(memory, a[3] as u32, a[2]);
            if der.is_empty() || Certificate::parse(&der).is_none() {
                return Some(fail(ctx, CRYPT_E_ASN1_EOD));
            }
            let object = new_object(ctx, der, false);
            add(ctx, memory, own(a[0]), object, a[4] as u32, a[5])
        }
        // (store, context, disposition, &context): a copy, with the
        // properties the certificate had.
        "CertAddCertificateContextToStore" => {
            let Some(source) = object_of(ctx, memory, a[1]) else { return Some(fail(ctx, E_INVALIDARG)) };
            let (der, hashed) = {
                let shared = ctx.shared.borrow();
                let object = &shared.ext.get::<State>().objects[source];
                (object.der.clone(), object.hashed)
            };
            let object = new_object(ctx, der, hashed);
            add(ctx, memory, own(a[0]), object, a[2] as u32, a[3])
        }
        // (store, context, disposition, &context): the same certificate.
        "CertAddCertificateLinkToStore" => {
            let Some(object) = object_of(ctx, memory, a[1]) else { return Some(fail(ctx, E_INVALIDARG)) };
            add(ctx, memory, own(a[0]), object, a[2] as u32, a[3])
        }
        "CertFindCertificateInStore" => find(ctx, memory, a),
        "CertDeleteCertificateFromStore" => {
            let entry = ctx.shared.borrow().ext.get::<State>().contexts.get(&own(a[0])).copied();
            let Some((store, object)) = entry else { return Some(fail(ctx, E_INVALIDARG)) };
            // (A collection's certificate goes from the store of its that
            // holds it, `cert2220.c`.)
            let mut from = Vec::new();
            holders(ctx, store, object, 0, &mut from);
            for store in from {
                if let Some(list) = ctx.shared.borrow_mut().ext.get_mut::<State>().stores.get_mut(&store) {
                    list.retain(|&o| o != object);
                }
                if let Some(key) = kept_key(ctx, store) {
                    super::certreg::remove(&key, &object_der(ctx, object));
                }
                refresh(ctx, store);
            }
            1
        }
        // (collection, sibling, flags, priority): the collection lists the
        // sibling's certificates too, the same ones (their properties are
        // shared), after what it has, as the sibling holds them at the
        // time (#2220); the collection keeps the sibling open, so closing
        // it leaves them there. CPython's `ssl.create_default_context`
        // gathers each location's CA and ROOT stores in one collection,
        // and failed with E_INVALIDARG when none could be added (#1913).
        "CertAddStoreToCollection" => {
            let (collection, sibling) = (own(a[0]), own(a[1]));
            let known = |store: u32| store != 0 && ctx.shared.borrow().nt6.stores.contains(&store);
            if !known(collection) || !known(sibling) {
                return Some(fail(ctx, E_INVALIDARG));
            }
            {
                let mut shared = ctx.shared.borrow_mut();
                let state = shared.ext.get_mut::<State>();
                state.members.entry(collection).or_default().push((sibling, a[2] as u32 & 1 != 0));
                rebuild(state, collection);
            }
            refresh(ctx, collection);
            super::certctl::added(ctx, collection, sibling);
            1
        }
        // (collection, sibling): the collection lists it no more.
        "CertRemoveStoreFromCollection" => {
            let (collection, sibling) = (own(a[0]), own(a[1]));
            let removed = {
                let mut shared = ctx.shared.borrow_mut();
                let state = shared.ext.get_mut::<State>();
                let removed = state.members.get_mut(&collection).and_then(|members| members.iter().position(|&(s, _)| s == sibling).map(|at| members.remove(at))).is_some();
                if removed {
                    rebuild(state, collection);
                }
                removed
            };
            if removed {
                refresh(ctx, collection);
                super::certctl::removed(ctx, collection, sibling);
            }
            0
        }
        "CertSaveStore" => save(ctx, memory, a),
        "CryptHashPublicKeyInfo" => hash_public_key_info(ctx, memory, a),
        _ => return None,
    })
}

/// CertCloseStore of one of this module's stores: its certificates go.
pub fn close(ctx: &ApiContext, store: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.stores.remove(&store);
    state.root_stores.remove(&store);
    state.kept.remove(&store);
    state.members.remove(&store);
    state.borrowed.remove(&store);
}

/// The certificate behind one of this module's contexts (its links and
/// copies made by a store share it), for its properties (`certprops`).
pub fn object_of_context(ctx: &ApiContext, context: u32) -> Option<usize> {
    ctx.shared.borrow().ext.get::<State>().contexts.get(&context).map(|&(_, object)| object)
}

#[cfg(test)]
#[path = "certstore_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "certstore_high_tests.rs"]
pub(crate) mod high_tests;

/// CERT_SHA1_HASH_PROP_ID was computed for `object` (a serialized store
/// keeps it).
pub fn set_hashed(ctx: &ApiContext, object: usize) {
    if let Some(o) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(object) {
        o.hashed = true;
    }
}
