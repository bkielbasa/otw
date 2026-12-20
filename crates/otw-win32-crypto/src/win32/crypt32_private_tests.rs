#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call32, x86, Calls, Sparse};

// ---- OSS globals ----

/// MSOSS.DLL as a test sees it: what was called, in order, and what each
/// function answers.
#[derive(Default)]
struct FakeOss {
    calls: Vec<(String, Vec<u32>)>,
    fail: Option<&'static str>,
    freed: Vec<u32>,
    next: u32,
}

impl OssRuntime for FakeOss {
    fn call(&mut self, function: &str, args: &[u32]) -> Option<u32> {
        self.calls.push((function.into(), args.to_vec()));
        if function == "ossGetOssGlobalSize" {
            return Some(0x2A0);
        }
        Some(u32::from(self.fail == Some(function)))
    }
    fn alloc(&mut self, size: u32) -> Option<u32> {
        assert_eq!(size, 0x2A0, "the size ossGetOssGlobalSize gave");
        self.next += 0x1000;
        Some(0x10_0000 + self.next)
    }
    fn free(&mut self, at: u32) {
        self.freed.push(at);
    }
}

#[test]
fn an_oss_global_is_made_with_msoss_as_crypt32_makes_it() {
    // WINTRUST's encoders pass what I_CryptGetOssGlobal gives straight
    // to MSOSS's ossEncode/ossDecode: an ossGlobal of its control table,
    // initialised by MSOSS itself and set to DER.
    let mut oss = FakeOss::default();
    let world = make_world(&mut oss, 0x7000_1000).unwrap();
    let names: Vec<&str> = oss.calls.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["ossGetOssGlobalSize", "ossinit", "ossSetEncodingRules", "ossSetEncodingFlags", "ossSetDecodingFlags"]);
    assert_eq!(oss.calls[1].1, [world, 0x7000_1000]);
    assert_eq!(oss.calls[2].1, [world, OSS_DER]);
    assert_eq!(oss.calls[3].1, [world, ENCODING_FLAGS]);
    assert_eq!(oss.calls[4].1, [world, DECODING_FLAGS]);
    assert!(oss.freed.is_empty());

    // A step that fails leaves nothing behind.
    let mut oss = FakeOss { fail: Some("ossinit"), ..Default::default() };
    assert_eq!(make_world(&mut oss, 0x7000_1000), None);
    assert_eq!(oss.freed.len(), 1);
    assert_eq!(oss.calls.len(), 2, "nothing after the failed step");

    // Ending one: ossterm, then the block goes.
    let mut oss = FakeOss::default();
    end_world(&mut oss, 0x55_0000);
    assert_eq!(oss.calls, [("ossterm".to_string(), vec![0x55_0000])]);
    assert_eq!(oss.freed, [0x55_0000]);
}

#[test]
fn oss_tables_have_indexes_and_each_thread_its_own_global() {
    let mut globals = OssGlobals::default();
    // Indexes from 1: WINTRUST's DllMain fails on 0.
    let wintrust = globals.install(0x7100_0000);
    let schannel = globals.install(0x7200_0000);
    assert_eq!((wintrust, schannel), (1, 2));
    assert_eq!(globals.table(wintrust), Some(0x7100_0000));
    assert_eq!(globals.table(0), None);
    assert_eq!(globals.table(3), None);

    globals.set_world(wintrust, 1, 0xA000);
    globals.set_world(wintrust, 2, 0xB000);
    globals.set_world(schannel, 1, 0xC000);
    assert_eq!(globals.world(wintrust, 1), Some(0xA000));
    assert_eq!(globals.world(wintrust, 2), Some(0xB000));
    assert_eq!(globals.world(schannel, 2), None, "made per thread");

    // Uninstalling ends the table's globals only; the index is gone.
    let mut ended = globals.uninstall(wintrust).unwrap();
    ended.sort();
    assert_eq!(ended, [0xA000, 0xB000]);
    assert_eq!(globals.table(wintrust), None);
    assert_eq!(globals.uninstall(wintrust), None);
    assert_eq!(globals.world(schannel, 1), Some(0xC000));
    // A new table gets a new index, not the old one.
    assert_eq!(globals.install(0x7300_0000), 3);
}

#[test]
fn oss_indexes_are_the_processes_own_and_a_bad_one_is_refused() {
    let (first, mut m1) = x86();
    let (second, mut m2) = x86();
    assert_eq!(call32(&first, &mut m1, "CRYPT32.dll", "I_CryptInstallOssGlobal", &[0x7100_0000, 0, 0]), 1);
    assert_eq!(call32(&first, &mut m1, "CRYPT32.dll", "I_CryptInstallOssGlobal", &[0x7200_0000, 0, 0]), 2);
    assert_eq!(call32(&second, &mut m2, "CRYPT32.dll", "I_CryptInstallOssGlobal", &[0x7300_0000, 0, 0]), 1);

    // An index never installed: NULL and E_INVALIDARG.
    assert_eq!(call32(&second, &mut m2, "CRYPT32.dll", "I_CryptGetOssGlobal", &[2]), 0);
    assert_eq!(second.shared.borrow().last_error, E_INVALIDARG);
    // A global made already is given again without MSOSS.
    first.shared.borrow_mut().ext.get_mut::<PrivateState>().oss.set_world(1, m1.current_thread(), 0xA000);
    assert_eq!(call32(&first, &mut m1, "CRYPT32.dll", "I_CryptGetOssGlobal", &[1]), 0xA000);
    // Uninstalling: once.
    assert_eq!(call32(&second, &mut m2, "CRYPT32.dll", "I_CryptUninstallOssGlobal", &[1]), 1);
    assert_eq!(call32(&second, &mut m2, "CRYPT32.dll", "I_CryptUninstallOssGlobal", &[1]), 0);
    assert_eq!(second.shared.borrow().last_error, E_INVALIDARG);
}

// ---- The LRU cache ----

const FREE: u32 = 0x4000_1000;
const HASH: u32 = 0x4000_2000;
const REMOVED: u32 = 0x4000_3000;

fn config(max_entries: u32) -> LruConfig {
    LruConfig { flags: 1, free: FREE, hash: HASH, removed: REMOVED, buckets: 3, max_entries }
}

fn frees(calls: &[Callback]) -> Vec<u32> {
    calls.iter().filter(|c| c.function == FREE).map(|c| c.args[0]).collect()
}

#[test]
fn a_full_cache_lets_its_least_recently_used_entry_go() {
    let mut lru = LruCaches::default();
    assert!(lru.create(1, config(3)));
    let mut calls = Vec::new();
    // Three certificates, as WINTRUST keeps them (its cache: 3 buckets,
    // 3 entries), each released by its creator once inserted.
    for (entry, name, hash) in [(10, "a", 7), (11, "b", 8), (12, "c", 9)] {
        assert!(lru.create_entry(entry, 1, name.as_bytes().to_vec(), hash, 0xD000 + entry));
        assert!(lru.insert(entry, 0, &mut calls));
        lru.release(entry, &mut calls);
    }
    assert!(calls.is_empty(), "the cache holds them");
    assert_eq!(lru.in_order(1), [10, 11, 12]);

    // Finding "a" makes it the most recently used...
    let found = lru.find(1, b"a", 7, true).unwrap();
    assert_eq!(found, 10);
    assert_eq!(lru.references(10), Some(2), "the cache's and the finder's");
    lru.release(found, &mut calls);
    assert_eq!(lru.in_order(1), [11, 12, 10]);

    // ...so a fourth pushes "b" out: told as removed (with the insert's
    // context), then its data freed, as nobody else holds it.
    assert!(lru.create_entry(13, 1, b"d".to_vec(), 10, 0xD00D));
    assert!(lru.insert(13, 0x77, &mut calls));
    assert_eq!(calls, [Callback { function: REMOVED, args: vec![0xD000 + 11, 0x77] }, Callback { function: FREE, args: vec![0xD000 + 11] }]);
    assert_eq!(lru.in_order(1), [12, 10, 13]);
    assert_eq!(lru.references(11), None);
}

#[test]
fn entries_match_by_bucket_and_identifier_and_find_without_data_does_not_touch() {
    let mut lru = LruCaches::default();
    lru.create(1, config(0));
    let mut calls = Vec::new();
    lru.create_entry(10, 1, b"same".to_vec(), 4, 0xA);
    lru.insert(10, 0, &mut calls);
    lru.create_entry(11, 1, b"other".to_vec(), 5, 0xB);
    lru.insert(11, 0, &mut calls);
    // The same bytes under another bucket: not it.
    assert_eq!(lru.find(1, b"same", 5, true), None);
    // Hashes that fall in one bucket: the bytes decide.
    assert_eq!(lru.find(1, b"same", 7, true), Some(10));
    assert_eq!(lru.find(1, b"nothing", 4, true), None);
    // I_CryptFindLruEntry holds the entry but does not count it as used.
    assert_eq!(lru.in_order(1), [11, 10]);
    assert_eq!(lru.find(1, b"other", 5, false), Some(11));
    assert_eq!(lru.in_order(1), [11, 10]);
    lru.touch(11);
    assert_eq!(lru.in_order(1), [10, 11]);
    // No limit: nothing goes.
    for entry in 20..40 {
        lru.create_entry(entry, 1, vec![entry as u8], u32::from(entry as u8), entry);
        lru.insert(entry, 0, &mut calls);
    }
    assert!(calls.is_empty());
}

#[test]
fn an_entry_goes_with_its_last_reference() {
    let mut lru = LruCaches::default();
    lru.create(1, config(0));
    let mut calls = Vec::new();
    lru.create_entry(10, 1, b"x".to_vec(), 0, 0xDA7A);
    lru.insert(10, 0, &mut calls);
    // Removed from the cache, still held by its creator: told, not freed.
    lru.remove(10, 0, 0x55, &mut calls);
    assert_eq!(calls, [Callback { function: REMOVED, args: vec![0xDA7A, 0x55] }]);
    assert_eq!(lru.references(10), Some(1));
    // Removing it again does nothing; nor does inserting twice.
    calls.clear();
    lru.remove(10, 0, 0, &mut calls);
    assert!(calls.is_empty());
    lru.release(10, &mut calls);
    assert_eq!(frees(&calls), [0xDA7A]);
    assert_eq!(lru.references(10), None);
}

#[test]
fn flushing_and_freeing_a_cache() {
    let mut lru = LruCaches::default();
    lru.create(1, config(0));
    let mut calls = Vec::new();
    for entry in [10, 11] {
        lru.create_entry(entry, 1, vec![entry as u8], 0, entry);
        lru.insert(entry, 0, &mut calls);
    }
    // WINTRUST holds 11 still.
    lru.release(10, &mut calls);
    // A flush with the "no removal call" flag: nobody told, 10 freed.
    assert!(lru.flush(1, LRU_NO_REMOVAL_CALL, 0x99, &mut calls));
    assert_eq!(calls, [Callback { function: FREE, args: vec![10] }]);
    assert!(lru.in_order(1).is_empty());

    // Freeing the cache with entries: told with no context when the
    // flags are 0 (as CRYPT32's final flush), freed when not held.
    calls.clear();
    lru.insert(11, 0, &mut calls);
    assert!(lru.free(1, 0, 0x99, &mut calls));
    assert_eq!(calls, [Callback { function: REMOVED, args: vec![11, 0] }]);
    assert_eq!(lru.config(1), None);
    // The entry outlives the cache and is freed with its function.
    calls.clear();
    lru.release(11, &mut calls);
    assert_eq!(frees(&calls), [11]);
    assert!(!lru.free(1, 0, 0, &mut calls));
}

#[test]
fn a_cache_needs_a_hash_but_not_buckets() {
    let mut lru = LruCaches::default();
    assert!(!lru.create(1, LruConfig { hash: 0, ..config(0) }));
    assert!(!lru.create_entry(5, 1, Vec::new(), 0, 0));
    // No buckets: made all the same (as on Windows), with one.
    assert!(lru.create(1, LruConfig { buckets: 0, ..config(0) }));
    assert_eq!(lru.config(1).map(|c| c.buckets), Some(1));
    assert!(lru.create_entry(5, 1, Vec::new(), 7, 0));
}

#[test]
fn the_cache_does_what_windows_did() {
    // The calls and callbacks of scripts/windows-oracle/crypt431.c, as
    // Windows made them: 3 buckets, at most 3 entries, the hash an
    // identifier's first byte. An entry is its letter; a context too.
    let mut lru = LruCaches::default();
    let mut calls = Vec::new();
    let make = |lru: &mut LruCaches, letter: u8| assert!(lru.create_entry(u32::from(letter), 1, vec![letter], u32::from(letter), u32::from(letter)));
    let removed = |data: u8, context: u32| Callback { function: REMOVED, args: vec![u32::from(data), context] };
    let free = |data: u8| Callback { function: FREE, args: vec![u32::from(data)] };
    assert!(lru.create(1, config(3)));
    for letter in [b'a', b'b', b'c'] {
        make(&mut lru, letter);
        lru.insert(u32::from(letter), 0, &mut calls);
        lru.release(u32::from(letter), &mut calls);
    }
    assert!(calls.is_empty());
    // Found with its data: a is used now, and held.
    let a = lru.find(1, b"a", u32::from(b'a'), true).unwrap();
    lru.release(a, &mut calls);
    assert_eq!(lru.find(1, b"x", u32::from(b'x'), true), None);
    // d in, with its context: b, the least recently used, goes.
    make(&mut lru, b'd');
    lru.insert(u32::from(b'd'), u32::from(b'C'), &mut calls);
    lru.release(u32::from(b'd'), &mut calls);
    assert_eq!(calls, [removed(b'b', u32::from(b'C')), free(b'b')]);
    assert_eq!(lru.find(1, b"b", u32::from(b'b'), false), None);
    // e, held, in (c goes) and removed with its context: freed at the
    // creator's release.
    calls.clear();
    make(&mut lru, b'e');
    lru.insert(u32::from(b'e'), 0, &mut calls);
    lru.remove(u32::from(b'e'), 0, u32::from(b'R'), &mut calls);
    assert_eq!(calls, [removed(b'c', 0), free(b'c'), removed(b'e', u32::from(b'R'))]);
    calls.clear();
    lru.release(u32::from(b'e'), &mut calls);
    assert_eq!(calls, [free(b'e')]);
    // f, held, in. A flush with flag 4: nobody told; d and a freed, in
    // bucket order (a and d share bucket 1, d the later); f stays held.
    calls.clear();
    make(&mut lru, b'f');
    lru.insert(u32::from(b'f'), 0, &mut calls);
    lru.flush(1, LRU_NO_REMOVAL_CALL, u32::from(b'F'), &mut calls);
    assert_eq!(calls, [free(b'd'), free(b'a')]);
    // f in again, the cache freed with flags 0: told with no context;
    // freed at its creator's release.
    calls.clear();
    lru.insert(u32::from(b'f'), 0, &mut calls);
    lru.free(1, 0, u32::from(b'X'), &mut calls);
    assert_eq!(calls, [removed(b'f', 0)]);
    calls.clear();
    lru.release(u32::from(b'f'), &mut calls);
    assert_eq!(calls, [free(b'f')]);
}

#[test]
fn the_lru_calls_run_the_programs_callbacks() {
    // Through the 32-bit calls: the configuration read from the program,
    // its hash called with the identifier blob, its free function with the
    // data.
    let ctx = ApiContext::default();
    let mut m = Calls::new(Sparse::new(4));
    m.result = 4; // every hash
    for (i, value) in [1, FREE, HASH, REMOVED, 3, 1].iter().enumerate() {
        let _ = m.write_u32(0x1000 + 4 * i as u32, *value);
    }
    let call = |m: &mut Calls, name: &str, args: &[u32]| super::call(&ctx, m, name, args).unwrap().value;
    assert_eq!(call(&mut m, "I_CryptCreateLruCache", &[0x1000, 0x1100]), 1);
    let cache = m.read_u32(0x1100).unwrap();
    assert_ne!(cache, 0);

    // The identifier: {size, bytes}.
    let _ = m.write_bytes(0x2000, &[4, 0, 0, 0, 0x10, 0x20, 0, 0]);
    let _ = m.write_bytes(0x2010, b"cert");
    assert_eq!(call(&mut m, "I_CryptCreateLruEntry", &[cache, 0x2000, 0xDA7A, 0x1104]), 1);
    let entry = m.read_u32(0x1104).unwrap();
    assert_eq!(m.calls.last().unwrap(), &(u64::from(HASH), vec![0x2000]));
    call(&mut m, "I_CryptInsertLruEntry", &[entry, 0]);
    call(&mut m, "I_CryptReleaseLruEntry", &[entry]);

    // Found again by its bytes (another blob holding the same).
    let _ = m.write_bytes(0x3000, &[4, 0, 0, 0, 0x10, 0x30, 0, 0]);
    let _ = m.write_bytes(0x3010, b"cert");
    assert_eq!(call(&mut m, "I_CryptFindLruEntryData", &[cache, 0x3000, 0x1108]), 0xDA7A);
    assert_eq!(m.read_u32(0x1108), Some(entry));
    call(&mut m, "I_CryptReleaseLruEntry", &[entry]);
    let _ = m.write_bytes(0x3010, b"cerT");
    assert_eq!(call(&mut m, "I_CryptFindLruEntryData", &[cache, 0x3000, 0x1108]), 0);
    assert_eq!(m.read_u32(0x1108), Some(0));

    // The cache full (1 entry): the next insert lets this one go.
    let _ = m.write_bytes(0x3010, b"next");
    call(&mut m, "I_CryptCreateLruEntry", &[cache, 0x3000, 0xBEEF, 0x110C]);
    let next = m.read_u32(0x110C).unwrap();
    m.calls.clear();
    call(&mut m, "I_CryptInsertLruEntry", &[next, 0x42]);
    assert_eq!(m.calls, [(u64::from(REMOVED), vec![0xDA7A, 0x42]), (u64::from(FREE), vec![0xDA7A])]);
    m.calls.clear();
    call(&mut m, "I_CryptFreeLruCache", &[cache, 0, 0]);
    assert_eq!(m.calls, [(u64::from(REMOVED), vec![0xBEEF, 0])]);
    call(&mut m, "I_CryptReleaseLruEntry", &[next]);
    assert_eq!(m.calls.last().unwrap(), &(u64::from(FREE), vec![0xBEEF]));

    // A configuration with no hash function: refused.
    let _ = m.write_u32(0x1008, 0);
    assert_eq!(call(&mut m, "I_CryptCreateLruCache", &[0x1000, 0x1100]), 0);
    assert_eq!(m.read_u32(0x1100), Some(0));
    assert_eq!(ctx.shared.borrow().last_error, E_INVALIDARG);
}

// ---- I_CryptGetDefaultCryptProv ----

#[test]
fn the_default_provider_is_opened_once_per_type() {
    assert_eq!(default_provider_type(0), Some(1));
    assert_eq!(default_provider_type(0x2400), Some(1)); // CALG_RSA_SIGN
    assert_eq!(default_provider_type(0xA400), Some(1)); // CALG_RSA_KEYX
    assert_eq!(default_provider_type(0x2200), Some(3)); // CALG_DSS_SIGN
    assert_eq!(default_provider_type(0x8004), None); // CALG_SHA1

    let (ctx, mut m) = x86();
    let rsa = call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptGetDefaultCryptProv", &[0]);
    assert_ne!(rsa, 0);
    assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptGetDefaultCryptProv", &[0xA400]), rsa, "kept");
    let dss = call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptGetDefaultCryptProv", &[0x2200]);
    assert!(dss != 0 && dss != rsa);
    assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptGetDefaultCryptProv", &[0x8004]), 0);
    assert_eq!(ctx.shared.borrow().last_error, E_INVALIDARG);
    // A provider the CryptoAPI knows: it hashes.
    let _ = m.write_u32(0x500, 0);
    assert_eq!(call32(&ctx, &mut m, "ADVAPI32.dll", "CryptCreateHash", &[rsa as u32, 0x8004, 0, 0, 0x500]), 1);
}
