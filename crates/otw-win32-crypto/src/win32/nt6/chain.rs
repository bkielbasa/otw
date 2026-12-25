//! CRYPT32's certificate chains (#1610): CertGetCertificateChain (a
//! CERT_CHAIN_CONTEXT with one simple chain, `trust::chain` building it),
//! CertDuplicateCertificateChain, CertFreeCertificateChain,
//! CertVerifyCertificateChainPolicy (CERT_CHAIN_POLICY_BASE and _SSL),
//! CertCreateCertificateChainEngine (an exclusive root store, more stores to
//! look in) and CertFreeCertificateChainEngine, for 32- and 64-bit
//! programs, with the layouts and answers measured on Windows
//! (`scripts/windows-oracle/chain1610.c`): the end element's context is
//! the one given; the others are contexts of a store of the engine's own;
//! a chain built leaves CRYPT_E_NOT_FOUND as the last error.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::certstore;
use super::fail;
use super::wintrust::{context_certificate, dword_field, field_at, layout, own, place, pointer_field, read_pointer_at, F};
use crate::win32::trust::chain::{self, Chain, Request, Roots, Usage};
use crate::win32::trust::der;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const E_INVALIDARG: u32 = 0x8007_0057;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CertFreeCertificateChain" | "CertDuplicateCertificateChain" | "CertFreeCertificateChainEngine" => 1,
        "CertCreateCertificateChainEngine" => 2,
        "CertVerifyCertificateChainPolicy" => 4,
        "CertGetCertificateChain" => 8,
        _ => return None,
    })
}

/// A chain engine's configuration.
#[derive(Clone, Debug, Default)]
struct Engine {
    /// hExclusiveRoot: the only roots trusted.
    exclusive: Option<u32>,
    /// rghAdditionalStore.
    additional: Vec<u32>,
}

#[derive(Debug, Default)]
pub struct State {
    engines: HashMap<u32, Engine>,
    /// Chains handed out: address to (the chain, references).
    chains: HashMap<u32, (Chain, u32)>,
    /// The store the elements above the end are in.
    store: u32,
}

// ── Layouts ──

const CHAIN_CONTEXT: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::D, F::P, F::D, F::D, F::D, F::G];
const SIMPLE_CHAIN: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::P, F::D, F::D];
const CHAIN_ELEMENT: &[F] = &[F::D, F::P, F::D, F::D, F::P, F::P, F::P, F::P];
const REVOCATION_INFO: &[F] = &[F::D, F::D, F::P, F::P, F::D, F::D, F::P];
const ENHKEY_USAGE: &[F] = &[F::D, F::P];
/// CERT_CHAIN_PARA's cbSize and RequestedUsage (dwType, Usage).
const CHAIN_PARA: &[F] = &[F::D, F::Align, F::D, F::Align, F::D, F::P];
const POLICY_PARA: &[F] = &[F::D, F::D, F::P];
const POLICY_STATUS: &[F] = &[F::D, F::D, F::D, F::D, F::P];
const SSL_EXTRA_PARA: &[F] = &[F::D, F::D, F::D, F::P];
const ENGINE_CONFIG: &[F] = &[F::D, F::P, F::P, F::P, F::D, F::P, F::D, F::D, F::D, F::D, F::P, F::P, F::D];

fn pointer_size(memory: &dyn GuestMemory) -> u32 {
    memory.ptr_size()
}

/// The OIDs of an array of `count` string pointers at `at`: the array and
/// the strings at their whole addresses, each pointer whole (#2157).
fn read_oids(memory: &mut dyn GuestMemory, count: u32, at: u64) -> Vec<Vec<u8>> {
    let size = u64::from(pointer_size(memory));
    (0..u64::from(count.min(64)))
        .filter_map(|i| {
            let text = read_pointer_at(memory, at + i * size);
            der::oid_bytes(&super::read_text_at(memory, text, false))
        })
        .collect()
}

/// CERT_CHAIN_PARA's RequestedUsage (CERT_USAGE_MATCH: dwType, then
/// CERT_ENHKEY_USAGE's count and list at the pointer's alignment), if its
/// size covers it.
fn requested_usage(memory: &mut dyn GuestMemory, para: u64) -> Option<Usage> {
    let (offsets, _) = layout(CHAIN_PARA, memory.ptr_size() == 8);
    let size = memory.read_u32_at(para).unwrap_or(0) as usize;
    if size < offsets[3] + pointer_size(memory) as usize {
        return None;
    }
    let kind = dword_field(memory, para, CHAIN_PARA, 1);
    let count = dword_field(memory, para, CHAIN_PARA, 2);
    let list = pointer_field(memory, para, CHAIN_PARA, 3);
    let oids = read_oids(memory, count, list);
    (!oids.is_empty()).then_some(Usage { all: kind == 0, oids })
}

/// A FILETIME at `at` as Unix seconds; the time now without one.
fn time_at(memory: &mut dyn GuestMemory, at: u64) -> i64 {
    if at == 0 {
        return crate::win32::clock::now_secs();
    }
    let low = u64::from(memory.read_u32_at(at).unwrap_or(0));
    let high = u64::from(memory.read_u32_at(at + 4).unwrap_or(0));
    ((high << 32 | low) / 10_000_000) as i64 - 11_644_473_600
}

/// The engine of a handle: HCCE_CURRENT_USER (0), HCCE_LOCAL_MACHINE (1)
/// and handles that are none are the default one.
fn engine(ctx: &ApiContext, handle: u32) -> Engine {
    ctx.shared.borrow().ext.get::<State>().engines.get(&handle).cloned().unwrap_or_default()
}

/// The store of the chains' elements above the end.
fn element_store(ctx: &ApiContext) -> u32 {
    let store = ctx.shared.borrow().ext.get::<State>().store;
    if store != 0 {
        return store;
    }
    let store = certstore::new_store(ctx);
    ctx.shared.borrow_mut().ext.get_mut::<State>().store = store;
    store
}

/// Room for an array of `count` pointers, one after another in the
/// process's pointer size; each one's offset.
fn pointers(b: &mut super::wintrust::Builder, count: usize) -> Vec<usize> {
    let size = if b.wide() { 8 } else { 4 };
    let start = (b.data(&vec![0; (count * size).max(1)]) - b.address(0)) as usize;
    (0..count).map(|i| start + i * size).collect()
}

/// Lay out the chain context; its address. `contexts`: each element's
/// CERT_CONTEXT.
fn lay_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, chain: &Chain, contexts: &[u64], flags: u32) -> u32 {
    place(ctx, memory, |b| {
        let wide = b.wide();
        let c = b.structure(CHAIN_CONTEXT);
        let at = b.address(c[0]);
        b.dword(c[0], layout(CHAIN_CONTEXT, wide).1 as u32);
        b.dword(c[1], chain.error);
        b.dword(c[2], chain.info);
        b.dword(c[3], 1);
        b.dword(c[9], flags);
        let list = pointers(b, 1);
        b.pointer(c[4], b.address(list[0]));
        let s = b.structure(SIMPLE_CHAIN);
        b.pointer(list[0], b.address(s[0]));
        b.dword(s[0], layout(SIMPLE_CHAIN, wide).1 as u32);
        b.dword(s[1], chain.error);
        b.dword(s[2], chain.info);
        b.dword(s[3], chain.elements.len() as u32);
        let list = pointers(b, chain.elements.len());
        b.pointer(s[4], list.first().map_or(0, |&p| b.address(p)));
        for (index, element) in chain.elements.iter().enumerate() {
            let e = b.structure(CHAIN_ELEMENT);
            b.pointer(list[index], b.address(e[0]));
            b.dword(e[0], layout(CHAIN_ELEMENT, wide).1 as u32);
            b.pointer(e[1], contexts[index]);
            b.dword(e[2], element.error);
            b.dword(e[3], element.info);
            if let Some(result) = element.revocation {
                let r = b.structure(REVOCATION_INFO);
                b.pointer(e[4], b.address(r[0]));
                b.dword(r[0], layout(REVOCATION_INFO, wide).1 as u32);
                b.dword(r[1], result);
            }
            // pIssuanceUsage (the policies) and pApplicationUsage: a
            // CERT_ENHKEY_USAGE of OID strings, NULL for any.
            for (field, list) in [(e[5], &element.issuance), (e[6], &element.application)] {
                let Some(usages) = list else { continue };
                let u = b.structure(ENHKEY_USAGE);
                b.pointer(field, b.address(u[0]));
                b.dword(u[0], usages.len() as u32);
                let items = pointers(b, usages.len());
                if let Some(&first) = items.first() {
                    b.pointer(u[1], b.address(first));
                }
                for (&item, usage) in items.iter().zip(usages) {
                    let text = b.oid(usage);
                    b.pointer(item, text);
                }
            }
        }
        at
    })
}

/// The usage properties a program set or removed (#1685) of the end
/// certificate (`end`, `der`), of the certificates of `stores` and of the
/// ROOT stores' roots: a chain's usages narrowed by them, as on Windows
/// (chain1610 round r1685, the prop- cases). Bytes that are no usages are
/// left out.
fn usage_properties(ctx: &ApiContext, end: u32, der: &[u8], stores: &[u32]) -> Vec<(Vec<u8>, Option<Vec<Vec<u8>>>)> {
    use super::certprops::{decode_usages, explicit, explicit_of_context, ENHKEY_USAGE};
    let decoded = |data: Option<Vec<u8>>| data.and_then(|d| decode_usages(&d));
    let mut out = Vec::new();
    if let Some(data) = explicit_of_context(ctx, end, ENHKEY_USAGE) {
        out.push((der.to_vec(), decoded(data)));
    }
    let mut objects: Vec<(Vec<u8>, usize)> = stores.iter().flat_map(|&s| certstore::objects(ctx, s)).collect();
    objects.extend(certstore::root_objects(ctx).into_iter().map(|o| (Vec::new(), o)));
    for (certificate, object) in objects {
        if let Some(data) = explicit(ctx, object, ENHKEY_USAGE) {
            let certificate = if certificate.is_empty() { certstore::object_der(ctx, object) } else { certificate };
            if !out.iter().any(|(c, _)| *c == certificate) {
                out.push((certificate, decoded(data)));
            }
        }
    }
    out
}

/// The default engine's roots: OTW's, and the ones programs added to the
/// machine's and the current user's ROOT stores, which Windows trusts at
/// once, in any process, until they are deleted; the machine's Disallowed
/// store's certificates distrusted (round r1718).
pub fn system_roots() -> Roots {
    let mut roots = Roots::system().with(super::certreg::added_roots());
    roots.distrusted = super::certreg::disallowed();
    roots
}

/// The chain of the context `end` (its certificate `der`) through the
/// certificates of `stores`, laid out as a chain context handed out (one
/// reference): its address and the chain. `end` is the program's pointer
/// whole: the end element's context is the one given (#2157).
#[allow(clippy::too_many_arguments)]
pub fn make_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, end: u64, der: &[u8], stores: &[u32], roots: &Roots, time: i64, usage: Option<Usage>, flags: u32) -> (u32, Chain) {
    let pool: Vec<Vec<u8>> = stores.iter().flat_map(|&s| certstore::certificates(ctx, s)).collect();
    let request = Request { time, usage, flags, properties: usage_properties(ctx, own(end), der, stores) };
    let built = chain::build(der, &pool, roots, &request);
    let store = element_store(ctx);
    let contexts: Vec<u64> = built
        .elements
        .iter()
        .enumerate()
        .map(|(index, element)| if index == 0 { end } else { u64::from(certstore::context_in(ctx, memory, store, &element.certificate)) })
        .collect();
    let at = lay_out(ctx, memory, &built, &contexts, flags);
    ctx.shared.borrow_mut().ext.get_mut::<State>().chains.insert(at, (built.clone(), 1));
    (at, built)
}

/// CertGetCertificateChain(engine, context, time, additional store, para,
/// flags, reserved, &chain).
fn get_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (handle, end, time, additional, para, flags, out) = (own(a[0]), a[1], a[2], own(a[3]), a[4], a[5] as u32, a[7]);
    if para == 0 || end == 0 || out == 0 {
        return fail(ctx, E_INVALIDARG);
    }
    let der = context_certificate(memory, end);
    if der.is_empty() {
        return fail(ctx, E_INVALIDARG);
    }
    let engine = engine(ctx, handle);
    // The context's hCertStore (OTW's store, or none of OTW's).
    let held_in = own(pointer_field(memory, end, super::wintrust::CERT_CONTEXT, 4));
    let stores: Vec<u32> = [additional, held_in].into_iter().filter(|&s| s != 0 && s != u32::MAX).chain(engine.additional.iter().copied()).collect();
    let roots = match engine.exclusive {
        Some(store) => Roots::exclusive(certstore::certificates(ctx, store)),
        None => system_roots(),
    };
    let (time, usage) = (time_at(memory, time), requested_usage(memory, para));
    let (at, _) = make_chain(ctx, memory, end, &der, &stores, &roots, time, usage, flags);
    let _ = memory.write_ptr_at(out, u64::from(at));
    // What Windows' engine leaves behind: CRYPT_E_NOT_FOUND, but nothing
    // after checking the end certificate's revocation alone.
    let end_only = flags & (chain::flags::REVOCATION_CHAIN | chain::flags::REVOCATION_CHAIN_EXCLUDE_ROOT) == 0
        && flags & chain::flags::REVOCATION_END_CERT != 0;
    super::set_error(ctx, if end_only { 0 } else { CRYPT_E_NOT_FOUND });
    1
}

/// CERT_CHAIN_POLICY_*: the OIDs that are small numbers.
const POLICY_BASE: u32 = 1;
const POLICY_AUTHENTICODE: u32 = 2;
const POLICY_AUTHENTICODE_TS: u32 = 3;
const POLICY_SSL: u32 = 4;
const POLICY_BASIC_CONSTRAINTS: u32 = 5;
const POLICY_NT_AUTH: u32 = 6;
const POLICY_MICROSOFT_ROOT: u32 = 7;
const POLICY_EV: u32 = 8;

/// CertVerifyCertificateChainPolicy(policy, chain, para, status).
fn verify_policy(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    // The policy: a small number (an OID string of the program's is none
    // of those).
    let policy = u32::try_from(a[0]).unwrap_or(0);
    let (chain_at, para, status) = (own(a[1]), a[2], a[3]);
    if !matches!(policy, POLICY_BASE..=POLICY_EV) {
        // No policy of that OID is installed.
        return fail(ctx, ERROR_FILE_NOT_FOUND);
    }
    let Some(chain) = ctx.shared.borrow().ext.get::<State>().chains.get(&chain_at).map(|(c, _)| c.clone()) else {
        return fail(ctx, E_INVALIDARG);
    };
    if status == 0 {
        return fail(ctx, E_INVALIDARG);
    }
    let (flags, extra) = if para == 0 { (0, 0) } else { (dword_field(memory, para, POLICY_PARA, 1), pointer_field(memory, para, POLICY_PARA, 2)) };
    let result = match policy {
        POLICY_BASE => chain::base(&chain, flags),
        POLICY_SSL => {
            // SSL_EXTRA_CERT_CHAIN_POLICY_PARA: its server name whole.
            let (checks, server) = if extra == 0 {
                (0, None)
            } else {
                let name = pointer_field(memory, extra, SSL_EXTRA_PARA, 3);
                (dword_field(memory, extra, SSL_EXTRA_PARA, 2), (name != 0).then(|| super::read_text_at(memory, name, true)))
            };
            chain::ssl(&chain, checks, server.as_deref())
        }
        POLICY_AUTHENTICODE | POLICY_AUTHENTICODE_TS => chain::authenticode(&chain, flags),
        POLICY_BASIC_CONSTRAINTS => chain::basic_constraints(&chain, flags),
        POLICY_NT_AUTH => chain::nt_auth(&chain, flags),
        POLICY_MICROSOFT_ROOT => chain::microsoft_root(&chain),
        _ => chain::extended_validation(),
    };
    for (index, value) in [(1, result.error), (2, result.chain as u32), (3, result.element as u32)] {
        let at = field_at(memory, status, POLICY_STATUS, index);
        let _ = memory.write_u32_at(at, value);
    }
    1
}

/// CertCreateCertificateChainEngine(config, &engine): a configuration at
/// least as big as the one before Windows 7's exclusive stores; it, its
/// list of stores and the out at their whole addresses (#2157).
fn create_engine(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let (config, out) = (a[0], a[1]);
    let (offsets, _) = layout(ENGINE_CONFIG, memory.ptr_size() == 8);
    let size = if config == 0 { 0 } else { memory.read_u32_at(config).unwrap_or(0) as usize };
    if size < offsets[10] || out == 0 {
        return fail(ctx, E_INVALIDARG);
    }
    let count = dword_field(memory, config, ENGINE_CONFIG, 4);
    let list = pointer_field(memory, config, ENGINE_CONFIG, 5);
    let pointer = u64::from(pointer_size(memory));
    let additional = (0..u64::from(count.min(64))).map(|i| own(read_pointer_at(memory, list + i * pointer))).filter(|&s| s != 0).collect();
    let exclusive = if size > offsets[10] { Some(own(pointer_field(memory, config, ENGINE_CONFIG, 10))).filter(|&s| s != 0) } else { None };
    let handle = super::alloc(ctx, 16);
    ctx.shared.borrow_mut().ext.get_mut::<State>().engines.insert(handle, Engine { exclusive, additional });
    let _ = memory.write_ptr_at(out, u64::from(handle));
    1
}

/// The functions take a 64-bit program's contexts, structures and outs
/// whole (#2157); chains and engines are OTW's blocks, below 4 GiB.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let a: Vec<u32> = args.iter().map(|&v| own(v)).collect();
    Some(match name {
        "CertGetCertificateChain" => get_chain(ctx, memory, args),
        "CertDuplicateCertificateChain" => match ctx.shared.borrow_mut().ext.get_mut::<State>().chains.get_mut(&a[0]) {
            Some((_, references)) => {
                *references += 1;
                args[0]
            }
            None => 0,
        },
        "CertFreeCertificateChain" => {
            let gone = {
                let mut shared = ctx.shared.borrow_mut();
                let chains = &mut shared.ext.get_mut::<State>().chains;
                match chains.get_mut(&a[0]) {
                    Some((_, references)) if *references > 1 => {
                        *references -= 1;
                        false
                    }
                    Some(_) => chains.remove(&a[0]).is_some(),
                    None => false,
                }
            };
            if gone {
                ctx.shared.borrow_mut().heap.free(a[0]);
            }
            0
        }
        "CertVerifyCertificateChainPolicy" => verify_policy(ctx, memory, args),
        "CertCreateCertificateChainEngine" => create_engine(ctx, memory, args),
        "CertFreeCertificateChainEngine" => {
            if ctx.shared.borrow_mut().ext.get_mut::<State>().engines.remove(&a[0]).is_some() {
                ctx.shared.borrow_mut().heap.free(a[0]);
            }
            0
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "chain_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "chain_high_tests.rs"]
mod high_tests;
