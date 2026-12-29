//! CRYPT32's private helpers, which the CryptoAPI DLLs of Internet
//! Explorer 5 (WINTRUST, SOFTPUB, SCHANNEL, XENROLL, MSCAT32, MSSIP32)
//! import from it (#431):
//!
//! - The OSS globals (`I_CryptInstallOssGlobal`, `I_CryptGetOssGlobal`,
//!   `I_CryptUninstallOssGlobal`). Those DLLs encode and decode ASN.1 with
//!   the OSS runtime in MSOSS.DLL; each hands CRYPT32 its own compiled
//!   control table once (its DllMain fails when it gets no index back) and
//!   later asks for the "OSS global" of that table: an `ossGlobal` block,
//!   one per thread, made with MSOSS's own `ossinit` and set to DER, that it
//!   then passes to `ossEncode`/`ossDecode` itself. Made here the same way,
//!   by calling the process's MSOSS.DLL.
//! - The LRU cache (`I_CryptCreateLruCache` and its entries): WINTRUST
//!   keeps the certificates it has looked at in one. A cache has a fixed
//!   number of buckets and at most a set number of entries (0: no limit);
//!   the configuration names the program's hash of an identifier, the
//!   function that frees an entry's data when the last reference to the
//!   entry goes, and one told when an entry leaves the cache. An entry
//!   is counted: the creator holds one reference, the cache another while
//!   the entry is in it, and each find one more.
//! - `I_CryptGetDefaultCryptProv`: a provider of the type an algorithm
//!   needs, opened once per process and kept (the caller does not release
//!   it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// E_INVALIDARG, as CRYPT32 sets it for an index or algorithm it lacks.
pub const E_INVALIDARG: u32 = 0x8007_0057;
/// E_OUTOFMEMORY.
pub const E_OUTOFMEMORY: u32 = 0x8007_000E;

/// The functions served here, with their argument counts.
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "I_CryptInstallOssGlobal" => 3,
        "I_CryptGetOssGlobal" | "I_CryptUninstallOssGlobal" => 1,
        "I_CryptCreateLruCache" => 2,
        "I_CryptFreeLruCache" | "I_CryptFlushLruCache" => 3,
        "I_CryptCreateLruEntry" => 4,
        "I_CryptInsertLruEntry" | "I_CryptFindLruEntry" | "I_CryptTouchLruEntry" => 2,
        "I_CryptRemoveLruEntry" | "I_CryptFindLruEntryData" => 3,
        "I_CryptReleaseLruEntry" | "I_CryptAddRefLruEntry" | "I_CryptGetLruEntryData" => 1,
        "I_CryptGetDefaultCryptProv" => 1,
        _ => return None,
    })
}

// ---------------------------------------------------------------------
// OSS globals

/// What OSS's runtime is asked, in the process: MSOSS.DLL's functions by
/// name (None when it has no such function or cannot be loaded), and
/// zeroed memory for an `ossGlobal`.
pub trait OssRuntime {
    fn call(&mut self, function: &str, args: &[u32]) -> Option<u32>;
    fn alloc(&mut self, size: u32) -> Option<u32>;
    fn free(&mut self, at: u32);
}

/// OSS's encoding rules: DER.
pub const OSS_DER: u32 = 3;
/// The encoding and decoding flags CRYPT32 gives each `ossGlobal`
/// (`ossSetEncodingFlags`, `ossSetDecodingFlags`).
pub const ENCODING_FLAGS: u32 = 0x280;
pub const DECODING_FLAGS: u32 = 0x600;

/// The OSS globals of a process: the control tables installed (by index,
/// from 1) and the `ossGlobal` each thread got of each.
#[derive(Debug, Default)]
pub struct OssGlobals {
    tables: Vec<Option<u32>>,
    worlds: BTreeMap<(u32, u32), u32>,
}

impl OssGlobals {
    /// A table's index (from 1).
    pub fn install(&mut self, table: u32) -> u32 {
        self.tables.push(Some(table));
        self.tables.len() as u32
    }

    /// The control table installed at `index`.
    pub fn table(&self, index: u32) -> Option<u32> {
        let at = index.checked_sub(1)? as usize;
        self.tables.get(at).copied().flatten()
    }

    /// The `ossGlobal` thread `thread` already has for `index`.
    pub fn world(&self, index: u32, thread: u32) -> Option<u32> {
        self.worlds.get(&(index, thread)).copied()
    }

    pub fn set_world(&mut self, index: u32, thread: u32, world: u32) {
        self.worlds.insert((index, thread), world);
    }

    /// Forget `index`: false when it was not installed; the `ossGlobal`s
    /// made of it, to end.
    pub fn uninstall(&mut self, index: u32) -> Option<Vec<u32>> {
        self.table(index)?;
        self.tables[index as usize - 1] = None;
        let worlds: Vec<(u32, u32)> = self.worlds.keys().filter(|(i, _)| *i == index).copied().collect();
        Some(worlds.into_iter().filter_map(|key| self.worlds.remove(&key)).collect())
    }
}

/// A new `ossGlobal` for `table`, as CRYPT32 makes one: the size MSOSS
/// asks for, zeroed, `ossinit` with the table, then DER and CRYPT32's
/// flags. None (and nothing left allocated) when any step fails.
pub fn make_world(runtime: &mut dyn OssRuntime, table: u32) -> Option<u32> {
    let size = runtime.call("ossGetOssGlobalSize", &[])?;
    let world = runtime.alloc(size)?;
    let steps: [(&str, u32); 4] = [
        ("ossinit", table),
        ("ossSetEncodingRules", OSS_DER),
        ("ossSetEncodingFlags", ENCODING_FLAGS),
        ("ossSetDecodingFlags", DECODING_FLAGS),
    ];
    for (function, value) in steps {
        if runtime.call(function, &[world, value]) != Some(0) {
            runtime.free(world);
            return None;
        }
    }
    Some(world)
}

/// End an `ossGlobal` (`ossterm`) and free it.
pub fn end_world(runtime: &mut dyn OssRuntime, world: u32) {
    let _ = runtime.call("ossterm", &[world]);
    runtime.free(world);
}

/// MSOSS.DLL in the program's process: loaded (the DLLs that install OSS
/// globals import it, so it is there already), its functions called.
struct ProcessOss<'a> {
    ctx: &'a ApiContext,
    memory: &'a mut dyn GuestMemory,
    module: Option<u32>,
}

impl ProcessOss<'_> {
    fn kernel32(&mut self, function: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(self.ctx, self.memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName(function.into()), args, 0)
            .map_or(0, |outcome| outcome.value)
    }

    /// MSOSS.DLL's handle: loaded once in the process, and kept.
    fn module(&mut self) -> Option<u32> {
        if self.module.is_none() {
            self.module = self.ctx.shared.borrow().ext.get::<PrivateState>().oss_module;
        }
        if self.module.is_none() {
            let name = crate::win32::nt6::alloc(self.ctx, 16);
            let _ = self.memory.write_bytes(name, b"MSOSS.DLL\0");
            let handle = self.kernel32("LoadLibraryA", &[name]);
            self.ctx.shared.borrow_mut().heap.free(name);
            self.module = (handle != 0).then_some(handle);
            self.ctx.shared.borrow_mut().ext.get_mut::<PrivateState>().oss_module = self.module;
        }
        self.module
    }
}

impl OssRuntime for ProcessOss<'_> {
    fn call(&mut self, function: &str, args: &[u32]) -> Option<u32> {
        let module = self.module()?;
        let import = crate::kernel::pe::ImportName::ByName(function.into());
        let address = crate::win32::module::proc_address(self.ctx, self.memory, module, &import, 0)?;
        self.memory.call_guest(address, args)
    }

    fn alloc(&mut self, size: u32) -> Option<u32> {
        let at = crate::win32::nt6::alloc(self.ctx, size.max(1));
        if at == 0 {
            return None;
        }
        let _ = self.memory.fill_bytes(at, 0, size as usize);
        Some(at)
    }

    fn free(&mut self, at: u32) {
        self.ctx.shared.borrow_mut().heap.free(at);
    }
}

// ---------------------------------------------------------------------
// The LRU cache

/// CRYPT_LRU_CACHE_CONFIG: what the program gives a new cache (its
/// functions whole: a 64-bit program's may be above 4 GiB, #2028).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LruConfig {
    pub flags: u32,
    /// (data): frees an entry's data, when its last reference goes.
    pub free: u64,
    /// (&identifier blob) -> hash.
    pub hash: u64,
    /// (data, removal context): an entry leaves the cache.
    pub removed: u64,
    pub buckets: u32,
    /// The most entries the cache holds (0: any number).
    pub max_entries: u32,
}

/// The entry's identifier is the caller's, not copied (it is matched the
/// same way).
pub const LRU_NO_COPY: u32 = 0x2;
/// I_CryptFlushLruCache's and I_CryptRemoveLruEntry's flag: the removal
/// function is not called.
pub const LRU_NO_REMOVAL_CALL: u32 = 0x4;

impl LruConfig {
    /// The program's structure at `at`: a DWORD, three pointers and two
    /// DWORDs, 24 bytes, a 64-bit program's 40 (measured, #2028).
    pub fn read(memory: &mut dyn GuestMemory, at: u64) -> Option<Self> {
        let pointer = u64::from(memory.ptr_size());
        let after = 4 * pointer;
        Some(Self {
            flags: memory.read_u32_at(at)?,
            free: memory.read_ptr_at(at + pointer)?,
            hash: memory.read_ptr_at(at + 2 * pointer)?,
            removed: memory.read_ptr_at(at + 3 * pointer)?,
            buckets: memory.read_u32_at(at + after)?,
            max_entries: memory.read_u32_at(at + after + 4)?,
        })
    }
}

/// A call of the program's own code an LRU operation makes, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Callback {
    pub function: u64,
    pub args: Vec<u64>,
}

#[derive(Debug)]
struct Cache {
    config: LruConfig,
    /// The entries in the cache.
    entries: Vec<u32>,
    /// Uses so far: each insert and find stamps its entry with the next.
    clock: u32,
}

#[derive(Debug)]
struct Entry {
    cache: u32,
    references: u32,
    identifier: Vec<u8>,
    bucket: u32,
    /// The program's pointer, whole.
    data: u64,
    /// When it was last used (inserted or found).
    used: u32,
    cached: bool,
}

/// A process's LRU caches and their entries, by handle.
#[derive(Debug, Default)]
pub struct LruCaches {
    caches: BTreeMap<u32, Cache>,
    entries: BTreeMap<u32, Entry>,
    /// Entries left of a freed cache: the free function it had.
    orphan_free: BTreeMap<u32, u64>,
}

impl LruCaches {
    /// A new cache under `handle`. False for a configuration with no hash
    /// function. One with no buckets is made, as on Windows (measured,
    /// #431), with one.
    pub fn create(&mut self, handle: u32, mut config: LruConfig) -> bool {
        if config.hash == 0 {
            return false;
        }
        config.buckets = config.buckets.max(1);
        self.caches.insert(handle, Cache { config, entries: Vec::new(), clock: 0 });
        true
    }

    pub fn config(&self, cache: u32) -> Option<LruConfig> {
        self.caches.get(&cache).map(|c| c.config)
    }

    /// A new entry, outside the cache, held once by its creator; `hash` is
    /// the program's hash of `identifier`.
    pub fn create_entry(&mut self, handle: u32, cache: u32, identifier: Vec<u8>, hash: u32, data: u64) -> bool {
        let Some(c) = self.caches.get(&cache) else {
            return false;
        };
        let bucket = hash % c.config.buckets;
        self.entries.insert(handle, Entry { cache, references: 1, identifier, bucket, data, used: 0, cached: false });
        true
    }

    pub fn references(&self, entry: u32) -> Option<u32> {
        self.entries.get(&entry).map(|e| e.references)
    }

    pub fn data(&self, entry: u32) -> Option<u64> {
        self.entries.get(&entry).map(|e| e.data)
    }

    /// The entries in the cache, least recently used first.
    pub fn in_order(&self, cache: u32) -> Vec<u32> {
        let mut entries = self.caches.get(&cache).map(|c| c.entries.clone()).unwrap_or_default();
        entries.sort_by_key(|e| self.entries.get(e).map_or(0, |e| e.used));
        entries
    }

    fn stamp(&mut self, entry: u32) {
        let Some(cache) = self.entries.get(&entry).map(|e| e.cache) else {
            return;
        };
        if let Some(c) = self.caches.get_mut(&cache) {
            c.clock += 1;
            let now = c.clock;
            if let Some(e) = self.entries.get_mut(&entry) {
                e.used = now;
            }
        }
    }

    pub fn add_ref(&mut self, entry: u32) {
        if let Some(e) = self.entries.get_mut(&entry) {
            e.references += 1;
        }
    }

    /// One reference less; at none the entry goes, and its data is freed
    /// with the cache's free function.
    pub fn release(&mut self, entry: u32, calls: &mut Vec<Callback>) {
        let Some(e) = self.entries.get_mut(&entry) else {
            return;
        };
        e.references = e.references.saturating_sub(1);
        if e.references > 0 {
            return;
        }
        let e = self.entries.remove(&entry).unwrap();
        let free = self.caches.get(&e.cache).map_or(0, |c| c.config.free);
        // A cache freed first: the entry's function as the cache had it.
        let free = if free != 0 { free } else { self.orphan_free.get(&entry).copied().unwrap_or(0) };
        self.orphan_free.remove(&entry);
        if free != 0 {
            calls.push(Callback { function: free, args: vec![e.data] });
        }
    }

    /// Take `entry` out of its cache: the removal function told (unless
    /// `flags` says not to), the cache's reference let go.
    fn unlink(&mut self, entry: u32, flags: u32, context: u64, calls: &mut Vec<Callback>) {
        let Some(e) = self.entries.get_mut(&entry) else {
            return;
        };
        if !e.cached {
            return;
        }
        e.cached = false;
        let (cache, data) = (e.cache, e.data);
        if let Some(c) = self.caches.get_mut(&cache) {
            c.entries.retain(|&x| x != entry);
            if c.config.removed != 0 && flags & LRU_NO_REMOVAL_CALL == 0 {
                calls.push(Callback { function: c.config.removed, args: vec![data, context] });
            }
        }
        self.release(entry, calls);
    }

    /// Put `entry` in its cache (the cache's reference): a full cache
    /// first lets its least recently used entry go.
    pub fn insert(&mut self, entry: u32, context: u64, calls: &mut Vec<Callback>) -> bool {
        let Some(cache) = self.entries.get(&entry).filter(|e| !e.cached).map(|e| e.cache) else {
            return false;
        };
        let Some(c) = self.caches.get(&cache) else {
            return false;
        };
        if c.config.max_entries != 0 && c.entries.len() as u32 >= c.config.max_entries {
            if let Some(&oldest) = self.in_order(cache).first() {
                self.unlink(oldest, 0, context, calls);
            }
        }
        self.add_ref(entry);
        if let Some(e) = self.entries.get_mut(&entry) {
            e.cached = true;
        }
        if let Some(c) = self.caches.get_mut(&cache) {
            c.entries.push(entry);
        }
        self.stamp(entry);
        true
    }

    /// The cached entry of `identifier` (with the hash the program gave
    /// it), with a reference for the caller; `touch` counts it as used.
    pub fn find(&mut self, cache: u32, identifier: &[u8], hash: u32, touch: bool) -> Option<u32> {
        let c = self.caches.get(&cache)?;
        let bucket = hash % c.config.buckets;
        let found = c.entries.iter().copied().find(|e| self.entries.get(e).is_some_and(|e| e.bucket == bucket && e.identifier == identifier))?;
        self.add_ref(found);
        if touch {
            self.stamp(found);
        }
        Some(found)
    }

    /// Count `entry` as used now.
    pub fn touch(&mut self, entry: u32) {
        if self.entries.get(&entry).is_some_and(|e| e.cached) {
            self.stamp(entry);
        }
    }

    pub fn remove(&mut self, entry: u32, flags: u32, context: u64, calls: &mut Vec<Callback>) {
        self.unlink(entry, flags, context, calls);
    }

    /// Every entry out of the cache, bucket by bucket, the last put in a
    /// bucket first (the order Windows lets them go in, measured, #431).
    pub fn flush(&mut self, cache: u32, flags: u32, context: u64, calls: &mut Vec<Callback>) -> bool {
        let Some(mut entries) = self.caches.get(&cache).map(|c| c.entries.clone()) else {
            return false;
        };
        entries.reverse();
        entries.sort_by_key(|e| self.entries.get(e).map_or(0, |e| e.bucket));
        for entry in entries {
            self.unlink(entry, flags, context, calls);
        }
        true
    }

    /// Flush the cache and forget it. Entries their creators still hold
    /// stay, with the cache's free function for when they go.
    pub fn free(&mut self, cache: u32, flags: u32, context: u64, calls: &mut Vec<Callback>) -> bool {
        let context = if flags != 0 { context } else { 0 };
        if !self.flush(cache, flags, context, calls) {
            return false;
        }
        let Some(c) = self.caches.remove(&cache) else {
            return false;
        };
        let left: Vec<u32> = self.entries.iter().filter(|(_, e)| e.cache == cache).map(|(&h, _)| h).collect();
        for entry in left {
            self.orphan_free.insert(entry, c.config.free);
        }
        true
    }
}

// ---------------------------------------------------------------------
// The state of a process, and the calls

/// CRYPT32's private state of a process.
#[derive(Debug, Default)]
pub struct PrivateState {
    pub oss: OssGlobals,
    pub lru: LruCaches,
    /// I_CryptGetDefaultCryptProv's providers, by provider type.
    pub providers: BTreeMap<u32, u32>,
    /// MSOSS.DLL, once loaded for the OSS globals.
    pub oss_module: Option<u32>,
}

/// The provider type I_CryptGetDefaultCryptProv opens for `algorithm`:
/// none given, RSA signing or key exchange: PROV_RSA_FULL; DSS signing:
/// PROV_DSS. Others are refused.
pub fn default_provider_type(algorithm: u32) -> Option<u32> {
    match algorithm {
        0 | 0x2400 | 0xA400 => Some(1),
        0x2200 => Some(3),
        _ => None,
    }
}

/// The blob at `at` ({size, pointer}): its bytes.
fn blob(memory: &mut dyn GuestMemory, at: u64) -> Vec<u8> {
    if at == 0 {
        return Vec::new();
    }
    let size = memory.read_u32_at(at).unwrap_or(0);
    let pointer = u64::from(memory.ptr_size());
    let data = memory.read_ptr_at(at + pointer).unwrap_or(0);
    if size == 0 || data == 0 {
        return Vec::new();
    }
    memory.read_bytes_at(data, size.min(1 << 20) as usize).unwrap_or_default()
}

fn run(memory: &mut dyn GuestMemory, calls: Vec<Callback>) {
    for call in calls {
        let _ = memory.call_guest_at(call.function, &call.args);
    }
}

fn state(ctx: &ApiContext) -> core::cell::RefMut<'_, PrivateState> {
    core::cell::RefMut::map(ctx.shared.borrow_mut(), |s| s.ext.get_mut::<PrivateState>())
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let done = |value: u32| Some(ApiOutcome::new(value, count));
    // The LRU cache's pointers (the identifier, the data, the contexts,
    // the variables that take the handles) are the program's: whole
    // (#2028, `scripts/windows-oracle/lru2028.c`).
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    match name {
        // (control table, flags, reserved): the table's index.
        "I_CryptInstallOssGlobal" => done(state(ctx).oss.install(args[0])),
        // (index): this thread's ossGlobal of the table, made at the first
        // call.
        "I_CryptGetOssGlobal" => {
            let thread = memory.current_thread();
            let (table, world) = {
                let s = state(ctx);
                (s.oss.table(args[0]), s.oss.world(args[0], thread))
            };
            if let Some(world) = world {
                return done(world);
            }
            let Some(table) = table else {
                set_error(ctx, E_INVALIDARG);
                return done(0);
            };
            let made = make_world(&mut ProcessOss { ctx, memory, module: None }, table);
            match made {
                Some(world) => {
                    state(ctx).oss.set_world(args[0], thread, world);
                    done(world)
                }
                None => {
                    set_error(ctx, E_OUTOFMEMORY);
                    done(0)
                }
            }
        }
        "I_CryptUninstallOssGlobal" => {
            let worlds = state(ctx).oss.uninstall(args[0]);
            let Some(worlds) = worlds else {
                set_error(ctx, E_INVALIDARG);
                return done(0);
            };
            let mut runtime = ProcessOss { ctx, memory, module: None };
            for world in worlds {
                end_world(&mut runtime, world);
            }
            done(1)
        }
        // (&config, &cache)
        "I_CryptCreateLruCache" => {
            let (given, out) = (whole(0), whole(1));
            let config = (given != 0).then(|| LruConfig::read(memory, given)).flatten();
            let handle = crate::win32::nt6::new_handle(ctx);
            if !config.is_some_and(|config| state(ctx).lru.create(handle, config)) {
                set_error(ctx, E_INVALIDARG);
                let _ = memory.write_ptr_at(out, 0);
                return done(0);
            }
            let _ = memory.write_ptr_at(out, handle.into());
            done(1)
        }
        // (cache, flags, removal context)
        "I_CryptFreeLruCache" | "I_CryptFlushLruCache" => {
            let mut calls = Vec::new();
            let context = whole(2);
            let ok = {
                let mut s = state(ctx);
                if name == "I_CryptFreeLruCache" {
                    s.lru.free(args[0], args[1], context, &mut calls)
                } else {
                    s.lru.flush(args[0], args[1], context, &mut calls)
                }
            };
            run(memory, calls);
            done(u32::from(ok))
        }
        // (cache, &identifier, data, &entry)
        "I_CryptCreateLruEntry" => {
            let Some(config) = state(ctx).lru.config(args[0]) else {
                set_error(ctx, E_INVALIDARG);
                return done(0);
            };
            let (id, data, out) = (whole(1), whole(2), whole(3));
            let identifier = blob(memory, id);
            let hash = memory.call_guest_at(config.hash, &[id]).unwrap_or(0) as u32;
            let handle = crate::win32::nt6::new_handle(ctx);
            state(ctx).lru.create_entry(handle, args[0], identifier, hash, data);
            let _ = memory.write_ptr_at(out, handle.into());
            done(1)
        }
        // (entry, removal context)
        "I_CryptInsertLruEntry" => {
            let mut calls = Vec::new();
            let context = whole(1);
            let ok = state(ctx).lru.insert(args[0], context, &mut calls);
            run(memory, calls);
            done(u32::from(ok))
        }
        // (entry, flags, removal context)
        "I_CryptRemoveLruEntry" => {
            let mut calls = Vec::new();
            let context = whole(2);
            state(ctx).lru.remove(args[0], args[1], context, &mut calls);
            run(memory, calls);
            done(1)
        }
        "I_CryptReleaseLruEntry" => {
            let mut calls = Vec::new();
            state(ctx).lru.release(args[0], &mut calls);
            run(memory, calls);
            done(0)
        }
        "I_CryptAddRefLruEntry" => {
            state(ctx).lru.add_ref(args[0]);
            done(0)
        }
        "I_CryptTouchLruEntry" => {
            state(ctx).lru.touch(args[0]);
            done(0)
        }
        "I_CryptGetLruEntryData" => Some(ApiOutcome::wide(state(ctx).lru.data(args[0]).unwrap_or(0), count)),
        // (cache, &identifier[, &entry]): the entry, or its data with the
        // entry (held) written out.
        "I_CryptFindLruEntry" | "I_CryptFindLruEntryData" => {
            let with_data = name == "I_CryptFindLruEntryData";
            let (id, out) = (whole(1), whole(2));
            let config = state(ctx).lru.config(args[0]);
            let Some(config) = config else {
                if with_data {
                    let _ = memory.write_ptr_at(out, 0);
                }
                return done(0);
            };
            let identifier = blob(memory, id);
            let hash = memory.call_guest_at(config.hash, &[id]).unwrap_or(0) as u32;
            let found = state(ctx).lru.find(args[0], &identifier, hash, with_data);
            if !with_data {
                return done(found.unwrap_or(0));
            }
            let _ = memory.write_ptr_at(out, found.unwrap_or(0).into());
            let data = found.and_then(|e| state(ctx).lru.data(e)).unwrap_or(0);
            Some(ApiOutcome::wide(data, count))
        }
        // (algorithm): the process's provider for it, kept.
        "I_CryptGetDefaultCryptProv" => {
            let Some(kind) = default_provider_type(args[0]) else {
                set_error(ctx, E_INVALIDARG);
                return done(0);
            };
            if let Some(&provider) = state(ctx).providers.get(&kind) {
                return done(provider);
            }
            // As CryptAcquireContext(CRYPT_VERIFYCONTEXT) of the type.
            let out = crate::win32::nt6::alloc(ctx, 8);
            // (OTW's own call: its own whole arguments, #2066.)
            let own = [u64::from(out), 0, 0, u64::from(kind), 0xF000_0000];
            let acquired = crate::win32::x64::as_call(ctx, &own, || {
                crate::win32::cryptapi::dispatch(ctx, memory, "CryptAcquireContextA", &[out, 0, 0, kind, 0xF000_0000])
            })
            .map_or(0, |outcome| outcome.value);
            let provider = if acquired != 0 { memory.read_u32(out).unwrap_or(0) } else { 0 };
            ctx.shared.borrow_mut().heap.free(out);
            if provider != 0 {
                state(ctx).providers.insert(kind, provider);
            }
            done(provider)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "crypt32_private_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "crypt32_lru_high_tests.rs"]
mod lru_high_tests;
