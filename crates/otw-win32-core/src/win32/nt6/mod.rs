//! Functions of Windows Vista and 7 (NT 6) and their neighbours that
//! current 64-bit programs call (Firefox among them), by DLL: process
//! memory and machine information (KERNEL32, PSAPI), the display and input
//! (USER32, GDI32, DWMAPI, IMM32, WTSAPI32), the network's configuration
//! (WININET, WINHTTP, IPHLPAPI, DNSAPI), certificate stores (CRYPT32), COM's
//! process-wide settings (OLE32, OLEAUT32) and URLMON's feature controls.
//!
//! Arguments arrive in full width, as in `nt`. Each answers for OTW's
//! machine: one display, the user's token, the network the host gives.
//! Where OTW has no such service the functions fail the way Windows does
//! without it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};

use crate::{
    kernel::pe::ImportName,
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

pub(crate) mod alloc2;
pub mod fiber;
pub mod kernelbase;
pub mod from_app;
pub mod absent;
pub mod apartment;
#[cfg(test)]
pub(crate) mod apartment_world;
pub mod classobj;
pub mod clr;
mod com;
pub mod display;
pub mod dispconfig;
mod geo;
pub mod agile;
pub mod rterror;
pub mod git;
mod guidstr;
pub mod marshal;
mod mkparse;
pub mod moniker;
mod moniker_bind;
mod oleobj;
pub mod olereg;
mod olestg;
mod moniker_compose;
mod moniker_persist;
mod oledata;
#[cfg(test)]
mod ole_world;
mod kernel;
pub mod localsrv;
mod locale_names;
pub mod locales;
pub mod time_names;
#[cfg(test)]
mod time_names_tests;
mod nls;
mod path;
mod process;
pub(in crate::win32) mod volume;
pub mod working_set;
mod sspi;
mod minidump;
pub(crate) mod mui;
mod calendar;
mod cpinfo;
pub(crate) mod datefmt;
mod windir;
pub use minidump::{crash_dump, current_registers, given_context, merged_context, set_thread_context, thread_context, write_context};
pub mod ctx_state;
pub mod thread_ctx;
mod netfx;
pub mod objctx;
pub mod proxy;
pub mod proxyargs;
pub mod proxymgr;
pub mod psmidl;
pub mod psreg;
mod strtoint;
mod url;
pub mod url_calls;
mod url_fixup;
mod url_more;
mod url_text;
pub mod file_url;
pub mod roiid;
pub mod rot;
pub mod typecomp;
pub mod typeinfo;
pub mod typelib;
mod ui10;
pub mod wer;
pub mod win10;
pub mod xcall;
pub mod appmodel;
mod backup;
// What VS Code's Code.exe imported and OTW lacked (#2197).
pub(in crate::win32) mod currency;
mod heapwalk;
pub mod iocount;
mod loaderlock;
mod memlock;
mod packages;
pub mod powerreq;
pub mod remotethread;

pub use display::{message_taken, set_graphics_mode};
pub use process::Counters;
pub use nls::known_locale_name;
pub use guidstr::clsid_from_string;

#[derive(Debug, Default)]
pub struct State {
    /// The most the process used: working set and private bytes.
    pub peak: (u64, u64),
    /// SetProcessShutdownParameters: level and flags.
    pub shutdown: Option<(u32, u32)>,
    /// Windows registered for touch input, with their flags.
    pub touch: HashMap<u32, u32>,
    /// Handles of power-setting and session notifications.
    pub notifications: HashSet<u32>,
    /// IP Helper change notifications: handle to (callback, context).
    pub ip_changes: HashMap<u32, (u64, u64)>,
    /// CoInitializeSecurity was called.
    pub com_security: bool,
    /// Each thread's COM error object (SetErrorInfo): the program's own
    /// object, its whole address (a 64-bit one may be above 4 GiB).
    pub error_info: HashMap<u32, u64>,
    /// Open certificate stores.
    pub stores: HashSet<u32>,
    /// AddDllDirectory's cookies handed out.
    pub dll_directories: u32,
    /// Function tables looked up through a callback
    /// (RtlInstallFunctionTableCallback).
    pub table_callbacks: Vec<clr::TableCallback>,
    /// CoIncrementMTAUsage's cookies held, and how many were handed out.
    pub mta_usage: HashSet<u32>,
    pub mta_cookies: u32,
    /// Input scopes set for windows (SetInputScopes).
    pub input_scopes: HashMap<u32, Vec<u32>>,
    /// A 32-bit process's DEP (SetProcessDEPPolicy), once asked or set.
    pub dep: Option<win10::Dep>,
    /// Each thread's message extra information (SetMessageExtraInfo),
    /// where it is not 0.
    pub message_extra: HashMap<u32, u64>,
    /// COM's context objects, by apartment (`objctx`).
    pub contexts: HashMap<u32, objctx::Context>,
    /// Windows Error Reporting's registrations (`wer`).
    pub wer: wer::State,
    /// DBGHELP's symbol handler (`dbghelp`).
    pub dbghelp: crate::win32::dbghelp::State,
    /// SetProcessWorkingSetSizeEx's limits, once set (`working_set`).
    pub working_set: Option<working_set::Limits>,
    /// The process's fibers and its fiber-local storage's slots (`fiber`).
    pub fibers: fiber::Fibers,
    /// The process's handles to the named pipe file system
    /// (`\Device\NamedPipe\`, `ipc::ntpipe`).
    pub pipe_fs: std::collections::BTreeSet<u32>,
    /// The trace handles, process snapshots and walk markers given out
    /// (`absent`).
    pub absent: absent::Handles,
    /// The keyboard layout DLLs' tables, once a program asked for them:
    /// where they are, by KLID (`kbddll`).
    pub kbd_tables: HashMap<u32, u32>,
    /// FindFirstVolume's searches: the drive letter after the one each
    /// gave last (`volume`).
    pub volume_finds: HashMap<u32, u8>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    process::arg_count(name)
        .or_else(|| fiber::arg_count(name))
        .or_else(|| kernelbase::arg_count(name))
        .or_else(|| from_app::arg_count(name))
        .or_else(|| absent::arg_count(name))
        .or_else(|| volume::arg_count(name))
        .or_else(|| working_set::arg_count(name))
        .or_else(|| geo::arg_count(name))
        .or_else(|| display::arg_count(name))
        .or_else(|| dispconfig::arg_count(name))
        // The leaves' (WinINet, IP Helper, DNS, WinHTTP, URLMON;
        // WinTrust, CryptoAPI's newer functions).
        .or_else(|| crate::win32::dlls::registry::nt6_arg_count(name))
        .or_else(|| com::arg_count(name))
        .or_else(|| path::arg_count(name))
        .or_else(|| sspi::arg_count(name))
        .or_else(|| kernel::arg_count(name))
        .or_else(|| objctx::arg_count(name))
        .or_else(|| guidstr::arg_count(name))
        .or_else(|| marshal::arg_count(name))
        .or_else(|| proxy::arg_count(name))
        .or_else(|| apartment::arg_count(name))
        .or_else(|| psreg::arg_count(name))
        .or_else(|| proxymgr::arg_count(name))
        .or_else(|| git::arg_count(name))
        .or_else(|| agile::arg_count(name))
        .or_else(|| rterror::arg_count(name))
        .or_else(|| oledata::arg_count(name))
        .or_else(|| mkparse::arg_count(name))
        .or_else(|| moniker::arg_count(name))
        .or_else(|| olereg::arg_count(name))
        .or_else(|| olestg::arg_count(name))
        .or_else(|| oleobj::arg_count(name))
        .or_else(|| typelib::arg_count(name))
        .or_else(|| clr::arg_count(name))
        .or_else(|| netfx::arg_count(name))
        .or_else(|| url::arg_count(name))
        .or_else(|| url_calls::arg_count(name))
        .or_else(|| url_more::arg_count(name))
        .or_else(|| file_url::arg_count(name))
        .or_else(|| strtoint::arg_count(name))
        .or_else(|| roiid::arg_count(name))
        .or_else(|| nls::arg_count(name))
        .or_else(|| mui::arg_count(name))
        .or_else(|| calendar::arg_count(name))
        .or_else(|| cpinfo::arg_count(name))
        .or_else(|| datefmt::arg_count(name))
        .or_else(|| windir::arg_count(name))
        .or_else(|| win10::arg_count(name))
        .or_else(|| appmodel::arg_count(name))
        .or_else(|| ui10::arg_count(name))
        .or_else(|| minidump::arg_count(name))
        .or_else(|| wer::arg_count(name))
        .or_else(|| crate::win32::dbghelp::arg_count(name))
        // What VS Code's Code.exe imported and OTW lacked (#2197).
        .or_else(|| memlock::arg_count(name))
        .or_else(|| iocount::arg_count(name))
        .or_else(|| backup::arg_count(name))
        .or_else(|| powerreq::arg_count(name))
        .or_else(|| heapwalk::arg_count(name))
        .or_else(|| loaderlock::arg_count(name))
        .or_else(|| currency::arg_count(name))
        .or_else(|| packages::arg_count(name))
        .or_else(|| remotethread::arg_count(name))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let mut a = args.to_vec();
    a.resize(count.max(args.len()), 0);
    if name == "RaiseFailFastException" {
        return Some(clr::fail_fast(memory, a[0]));
    }
    if name == "BaseThreadInitThunk" {
        return win10::thread_returned(ctx, memory, a[0]);
    }
    if let Some(outcome) = fiber::exits(ctx, memory, name, &a).or_else(|| kernelbase::exits(ctx, memory, name, &a)).or_else(|| agile::exits(name)) {
        return Some(outcome);
    }
    // A proxy's method takes its own arguments off a 32-bit caller's stack.
    if let Some(outcome) = proxy::call(ctx, memory, name, &a) {
        return Some(outcome);
    }
    let value = process::call(ctx, memory, name, &a)
        .or_else(|| fiber::call(ctx, memory, name, &a))
        .or_else(|| kernelbase::call(ctx, memory, name, &a))
        .or_else(|| from_app::call(ctx, memory, name, &a))
        .or_else(|| absent::call(ctx, memory, name, &a))
        .or_else(|| volume::call(ctx, memory, name, &a))
        .or_else(|| working_set::call(ctx, memory, name, &a))
        .or_else(|| geo::call(ctx, memory, name, &a))
        .or_else(|| display::call(ctx, memory, name, &a))
        .or_else(|| dispconfig::call(ctx, memory, name, &a))
        .or_else(|| crate::win32::dlls::registry::nt6_call(ctx, memory, name, &a))
        .or_else(|| com::call(ctx, memory, name, &a))
        .or_else(|| path::call(ctx, memory, name, &a))
        .or_else(|| sspi::call(ctx, memory, name, &a))
        .or_else(|| kernel::call(ctx, memory, name, &a))
        .or_else(|| objctx::call(ctx, memory, name, &a))
        .or_else(|| guidstr::call(ctx, memory, name, &a))
        .or_else(|| marshal::call(ctx, memory, name, &a))
        .or_else(|| apartment::call(ctx, memory, name, &a))
        .or_else(|| psreg::call(ctx, memory, name, &a))
        .or_else(|| proxymgr::call(ctx, memory, name, &a))
        .or_else(|| git::call(ctx, memory, name, &a))
        .or_else(|| agile::call(ctx, memory, name, &a))
        .or_else(|| rterror::call(ctx, memory, name, &a))
        .or_else(|| oledata::call(ctx, memory, name, &a))
        .or_else(|| mkparse::call(ctx, memory, name, &a))
        .or_else(|| moniker::call(ctx, memory, name, &a))
        .or_else(|| olereg::call(ctx, memory, name, &a))
        .or_else(|| olestg::call(ctx, memory, name, &a))
        .or_else(|| oleobj::call(ctx, memory, name, &a))
        .or_else(|| typelib::call(ctx, memory, name, &a))
        .or_else(|| clr::call(ctx, memory, name, &a))
        .or_else(|| netfx::call(ctx, memory, name, &a))
        .or_else(|| url::call(ctx, memory, name, &a))
        .or_else(|| url_calls::call(ctx, memory, name, &a))
        .or_else(|| url_more::call(ctx, memory, name, &a))
        .or_else(|| file_url::call(ctx, memory, name, &a))
        .or_else(|| strtoint::call(ctx, memory, name, &a))
        .or_else(|| roiid::call(ctx, memory, name, &a))
        .or_else(|| nls::call(ctx, memory, name, &a))
        .or_else(|| mui::call(ctx, memory, name, &a))
        .or_else(|| calendar::call(ctx, memory, name, &a))
        .or_else(|| cpinfo::call(ctx, memory, name, &a))
        .or_else(|| datefmt::call(ctx, memory, name, &a))
        .or_else(|| windir::call(ctx, memory, name, &a))
        .or_else(|| win10::call(ctx, memory, name, &a))
        .or_else(|| ui10::call(ctx, memory, name, &a))
        .or_else(|| minidump::call(ctx, memory, name, &a))
        .or_else(|| wer::call(ctx, memory, name, &a))
        .or_else(|| crate::win32::dbghelp::call(ctx, memory, name, &a))
        // What VS Code's Code.exe imported and OTW lacked (#2197).
        .or_else(|| memlock::call(ctx, memory, name, &a))
        .or_else(|| iocount::call(ctx, memory, name, &a))
        .or_else(|| backup::call(ctx, memory, name, &a))
        .or_else(|| powerreq::call(ctx, memory, name, &a))
        .or_else(|| heapwalk::call(ctx, memory, name, &a))
        .or_else(|| loaderlock::call(ctx, memory, name, &a))
        .or_else(|| currency::call(ctx, memory, name, &a))
        .or_else(|| packages::call(ctx, memory, name, &a))
        .or_else(|| appmodel::call(ctx, memory, name, &a))
        .or_else(|| remotethread::call(ctx, memory, name, &a))?;
    Some(ApiOutcome::wide(value, count))
}

/// Call another of the subsystem's functions (32-bit arguments).
pub fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

pub fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// Fail with `code` as the last error: FALSE / NULL.
pub fn fail(ctx: &ApiContext, code: u32) -> u64 {
    set_error(ctx, code);
    0
}

pub fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

pub fn new_handle(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow_mut().alloc_handle()
}

/// Text in UTF-16 or ANSI, terminated, at `va`.
pub fn write_text(memory: &mut dyn GuestMemory, va: u32, text: &str, wide: bool) {
    write_text_at(memory, u64::from(va), text, wide);
}

pub fn read_text(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    read_text_at(memory, u64::from(va), wide)
}

/// [`write_text`] at a whole address: a 64-bit program's may be above
/// 4 GiB (#1963).
pub fn write_text_at(memory: &mut dyn GuestMemory, va: u64, text: &str, wide: bool) {
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide_at(memory, va, &units, true);
    } else {
        let mut bytes = crate::win32::unicode::string_to_cp(text);
        bytes.push(0);
        let _ = memory.write_bytes_at(va, &bytes);
    }
}

/// [`read_text`] at a whole address (#1963).
pub fn read_text_at(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, va)).into_owned()
    }
}

/// The length of `text` in the units a W (UTF-16) or A function counts.
pub fn text_units(text: &str, wide: bool) -> u32 {
    if wide { text.encode_utf16().count() as u32 } else { crate::win32::unicode::string_to_cp(text).len() as u32 }
}

/// Whether `handle` names this process (its pseudo-handle or a handle
/// opened to it); `None` when it is no process handle at all.
fn own_process(ctx: &ApiContext, handle: u64) -> Option<bool> {
    let me = ctx.shared.borrow().pid;
    if handle as u32 == u32::MAX {
        return Some(true);
    }
    crate::win32::sync::process_id(ctx, handle as u32).map(|pid| pid == me)
}

#[cfg(any(test, feature = "testing"))]
pub mod testing {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::win32::{ApiContext, GuestMemory};

    /// Memory anywhere, made as it is written, of a 32- or 64-bit process.
    pub struct Sparse(pub Bytes, pub u32);

    impl Sparse {
        pub fn new(ptr_size: u32) -> Self {
            Self(Default::default(), ptr_size)
        }
    }

    /// `text` as a call to `function` takes it in guest memory: UTF-16
    /// with a two-byte terminator for a W function, else the bytes with
    /// one zero byte. (A test that wrote UTF-8 for CreateFileW saw
    /// ERROR_FILE_NOT_FOUND, #1411: the function read "C:\\..." as
    /// the wide characters made of two letters each.)
    pub fn guest_string(function: &str, text: &str) -> Vec<u8> {
        if function.ends_with('W') {
            text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect()
        } else {
            [text.as_bytes(), &[0]].concat()
        }
    }

    const PAGE: usize = 0x1000;

    /// A page of [`Bytes`]: its bytes, and which of them were written.
    #[derive(Clone)]
    struct Page {
        bytes: [u8; PAGE],
        written: [u64; PAGE / 64],
    }

    /// The bytes written to a [`Sparse`] memory (0 where none was), kept
    /// in pages: a picture's pixels read and written a byte at a time in
    /// a map of bytes made the drawing tests take seconds each (#937).
    #[derive(Clone, Default)]
    pub struct Bytes(std::collections::BTreeMap<u32, Box<Page>>);

    impl Bytes {
        /// Whether the byte at `va` was written.
        pub fn contains_key(&self, va: &u32) -> bool {
            let at = *va as usize % PAGE;
            self.0.get(&(va / PAGE as u32)).is_some_and(|p| p.written[at / 64] >> (at % 64) & 1 != 0)
        }

        /// How many bytes were written.
        pub fn len(&self) -> usize {
            self.0.values().map(|p| p.written.iter().map(|w| w.count_ones() as usize).sum::<usize>()).sum()
        }

        pub fn is_empty(&self) -> bool {
            self.len() == 0
        }
    }

    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            let mut out = vec![0; len];
            let mut done = 0;
            while done < len {
                let at = va.wrapping_add(done as u32);
                let offset = at as usize % PAGE;
                let n = (PAGE - offset).min(len - done);
                if let Some(page) = self.0 .0.get(&(at / PAGE as u32)) {
                    out[done..done + n].copy_from_slice(&page.bytes[offset..offset + n]);
                }
                done += n;
            }
            Some(out)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            let mut done = 0;
            while done < bytes.len() {
                let at = va.wrapping_add(done as u32);
                let offset = at as usize % PAGE;
                let n = (PAGE - offset).min(bytes.len() - done);
                let page = self.0 .0.entry(at / PAGE as u32).or_insert_with(|| Box::new(Page { bytes: [0; PAGE], written: [0; PAGE / 64] }));
                page.bytes[offset..offset + n].copy_from_slice(&bytes[done..done + n]);
                for i in offset..offset + n {
                    page.written[i / 64] |= 1 << (i % 64);
                }
                done += n;
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            self.1
        }
    }

    /// Code above 4 GiB (JIT code, a DLL placed high): its low half is an
    /// address of its own, so a call cut to it would land elsewhere (#271).
    pub const HIGH: u64 = 0x1_2345_6780;

    /// [`Sparse`] memory that records the guest calls made, with the whole
    /// address called, each returning `result`.
    pub struct Calls {
        pub memory: Sparse,
        pub calls: Vec<(u64, Vec<u64>)>,
        pub result: u64,
        /// The threads created: start and parameter.
        pub threads: Vec<(u32, u32)>,
        /// Where the next region is mapped (`map_region`).
        pub next_region: u32,
        pub arm64: bool,
        /// ECX of each call a 32-bit program's function was made with
        /// (`this` of a member function), in the order of `calls`.
        pub this: Vec<Option<u32>>,
    }

    impl Calls {
        pub fn new(memory: Sparse) -> Self {
            Self { memory, calls: Vec::new(), result: 0, threads: Vec::new(), next_region: 0x3000_0000, arm64: false, this: Vec::new() }
        }
    }

    impl GuestMemory for Calls {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            Some(self.result)
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.call_guest_at(func.into(), args)
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            self.this.resize(self.calls.len(), None);
            self.this.push(ecx);
            self.call_guest_at(func.into(), &wide).map(|value| value as u32)
        }
        fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
            let at = self.next_region;
            self.next_region += (size + 0xFFFF) & !0xFFFF;
            Some(at)
        }
        fn create_thread(&mut self, entry: u32, param: u32, _stack_size: u32) -> Option<u32> {
            self.threads.push((entry, param));
            Some(0x700 + self.threads.len() as u32)
        }
        fn is_arm64(&self) -> bool {
            self.arm64
        }
    }

    /// A 64-bit process's memory: below 4 GiB [`Calls`]' (the calls made,
    /// recorded with their whole addresses and arguments), above it bytes
    /// of its own (where a program's own heap may be, #1637, #1648).
    pub struct High {
        pub low: Calls,
        pub high: std::collections::BTreeMap<u64, u8>,
        /// What a method called gives back through an out pointer:
        /// (method, the argument that is the out pointer, the pointer
        /// written there), as a QueryInterface does.
        pub answers: Vec<(u64, usize, u64)>,
        /// What to look at while a function is called: (function, the
        /// argument that is a pointer, the offset of a pointer to follow
        /// in what it points at or none, how many bytes); what was there
        /// lands in `seen` as (function, its arguments, the bytes), e.g.
        /// a structure in OTW's scratch memory, reused once the call is
        /// over.
        pub peeks: Vec<(u64, usize, Option<u64>, usize)>,
        pub seen: Vec<(u64, Vec<u64>, Vec<u8>)>,
        /// What a function called writes back into what an argument
        /// points at, after the peeks: (function, the argument, the
        /// offset, the bytes), as a window procedure answers a
        /// notification's structure; each its first call only.
        pub writes: Vec<(u64, usize, u64, Vec<u8>)>,
    }

    impl High {
        pub fn new() -> Self {
            Self { low: Calls::new(Sparse::new(8)), high: Default::default(), answers: Vec::new(), peeks: Vec::new(), seen: Vec::new(), writes: Vec::new() }
        }

        /// A program's COM object at `object`, its vtable at `vtable`
        /// holding `methods` (QueryInterface, AddRef, Release, ...).
        pub fn object(&mut self, object: u64, vtable: u64, methods: &[u64]) {
            let _ = self.write_bytes_at(object, &vtable.to_le_bytes());
            for (slot, method) in methods.iter().enumerate() {
                let _ = self.write_bytes_at(vtable + 8 * slot as u64, &method.to_le_bytes());
            }
        }

        /// The calls made since the last look.
        pub fn take_calls(&mut self) -> Vec<(u64, Vec<u64>)> {
            std::mem::take(&mut self.low.calls)
        }
    }

    impl Default for High {
        fn default() -> Self {
            Self::new()
        }
    }

    /// A PE32+ image at `module` whose resource directory holds one
    /// resource of type `kind` named `name` (language 0x409), `data` its
    /// bytes: what LoadMenu, LoadBitmap, CreateDialogParam and the like
    /// find by a name.
    pub fn resource_module(memory: &mut dyn GuestMemory, module: u64, kind: u32, name: &str, data: &[u8]) {
        let mut header = vec![0u8; 0x200];
        header[..2].copy_from_slice(b"MZ");
        header[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        header[0x80..0x84].copy_from_slice(b"PE\0\0");
        // The optional header at 0x98: PE32+, its data directories at
        // +112, their count before them; the resource directory third.
        header[0x98..0x9A].copy_from_slice(&0x20Bu16.to_le_bytes());
        let table = 0x98 + 112;
        header[table - 4..table].copy_from_slice(&16u32.to_le_bytes());
        header[table + 16..table + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        let _ = memory.write_bytes_at(module, &header);
        // type -> name -> language -> data entry (offsets from the
        // directory's start, a subdirectory's with the high bit).
        let directory = |named: u16, ids: u16, id: u32, value: u32| {
            let mut bytes = vec![0u8; 24];
            bytes[12..14].copy_from_slice(&named.to_le_bytes());
            bytes[14..16].copy_from_slice(&ids.to_le_bytes());
            bytes[16..20].copy_from_slice(&id.to_le_bytes());
            bytes[20..24].copy_from_slice(&value.to_le_bytes());
            bytes
        };
        let mut tree = directory(0, 1, kind, 0x8000_0018);
        tree.extend(directory(1, 0, 0x8000_0058, 0x8000_0030));
        tree.extend(directory(0, 1, 0x409, 0x48));
        tree.extend_from_slice(&0x1080u32.to_le_bytes());
        tree.extend_from_slice(&(data.len() as u32).to_le_bytes());
        tree.extend_from_slice(&[0; 8]);
        let units: Vec<u16> = name.encode_utf16().collect();
        tree.extend_from_slice(&(units.len() as u16).to_le_bytes());
        tree.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        assert!(tree.len() <= 0x80, "a shorter name");
        let _ = memory.write_bytes_at(module + 0x1000, &tree);
        let _ = memory.write_bytes_at(module + 0x1080, data);
    }

    impl GuestMemory for High {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.low.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.low.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.low.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        /// OTW's own regions (a mapped subresource) below 4 GiB, as
        /// [`Calls`] makes them.
        fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
            self.low.map_region(preferred, size)
        }
        fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            match u32::try_from(va) {
                Ok(low) => self.low.read_bytes(low, len),
                Err(_) => Some((0..len as u64).map(|i| self.high.get(&(va + i)).copied().unwrap_or(0)).collect()),
            }
        }
        fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
            match u32::try_from(va) {
                Ok(low) => self.low.write_bytes(low, bytes),
                Err(_) => {
                    for (i, &b) in bytes.iter().enumerate() {
                        self.high.insert(va + i as u64, b);
                    }
                    Some(())
                }
            }
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            let answers: Vec<(u64, u64)> = self.answers.iter().filter(|a| a.0 == func).filter_map(|&(_, at, value)| Some((*args.get(at)?, value))).collect();
            for (out, value) in answers {
                let _ = self.write_bytes_at(out, &value.to_le_bytes());
            }
            let peeks: Vec<(u64, Option<u64>, usize)> = self.peeks.iter().filter(|p| p.0 == func).filter_map(|&(_, at, follow, len)| Some((*args.get(at)?, follow, len))).collect();
            for (va, follow, len) in peeks {
                let va = match follow {
                    Some(offset) => self.read_bytes_at(va + offset, 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap_or_default())),
                    None => va,
                };
                let bytes = self.read_bytes_at(va, len).unwrap_or_default();
                self.seen.push((func, args.to_vec(), bytes));
            }
            if let Some(index) = self.writes.iter().position(|w| w.0 == func) {
                let (_, at, offset, bytes) = self.writes.remove(index);
                if let Some(&va) = args.get(at) {
                    let _ = self.write_bytes_at(va + offset, &bytes);
                }
            }
            self.low.call_guest_at(func, args)
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.call_guest_at(func.into(), args)
        }
    }

    /// A 64-bit process's context and memory.
    pub fn x64() -> (ApiContext, Sparse) {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        (ctx, Sparse::new(8))
    }

    pub fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        super::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
    }

    pub fn last_error(ctx: &ApiContext) -> u32 {
        ctx.shared.borrow().last_error
    }

    /// A 32-bit process's context and memory.
    pub fn x86() -> (ApiContext, Sparse) {
        (ApiContext::default(), Sparse::new(4))
    }

    /// A 32-bit program's call of `name` in `dll`, as its import makes it:
    /// through the system call interface, the arguments on its stack.
    pub fn call32(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u64 {
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        let import = ImportName::ByName(name.into());
        let count = SystemCalls::arg_count(ctx, dll, &import).unwrap_or_else(|| panic!("{name}: no 32-bit implementation"));
        assert_eq!(count, args.len(), "{name}'s stack arguments");
        SystemCalls::call(ctx, memory, dll, &import, &Args::narrow(args), 0)
            .map(|outcome| u64::from(outcome.value))
            .unwrap_or_else(|| panic!("{name}: not handled for 32-bit programs"))
    }

    pub fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    pub fn read_wide(memory: &mut Sparse, va: u32) -> String {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
    }

    #[cfg(test)]
    mod tests {
        #[allow(unused_imports)]
        use crate::platform as std;
        #[allow(unused_imports)]
        use crate::platform::prelude::*;
        use super::*;

        #[test]
        fn sparse_memory_reads_what_was_written_across_pages_and_0_elsewhere() {
            let mut memory = Sparse::new(4);
            assert!(memory.0.is_empty());
            // Across a page's end, and at the top of the address space.
            let bytes: Vec<u8> = (0..300u32).map(|i| i as u8 | 1).collect();
            memory.write_bytes(0x1F00, &bytes).unwrap();
            memory.write_bytes(0xFFFF_FFFE, &[7, 8]).unwrap();
            assert_eq!(memory.read_bytes(0x1F00, 300).unwrap(), bytes);
            assert_eq!(memory.read_bytes(0x1EFE, 4).unwrap(), [0, 0, 1, 1]);
            assert_eq!(memory.read_bytes(0x202B, 2).unwrap(), [bytes[299], 0]);
            assert_eq!(memory.read_bytes(0xFFFF_FFFE, 2).unwrap(), [7, 8]);
            assert_eq!(memory.read_bytes(0x9000, 3).unwrap(), [0; 3], "never written");
            // Which bytes were written, a 0 too.
            memory.write_bytes(0x5000, &[0]).unwrap();
            assert!(memory.0.contains_key(&0x5000) && memory.0.contains_key(&0x202B));
            assert!(!memory.0.contains_key(&0x5001) && !memory.0.contains_key(&0x202C) && !memory.0.contains_key(&0x1EFF));
            assert_eq!(memory.0.len(), 303);
            // Written again: counted once.
            memory.write_u32(0x1F00, 0xAABB_CCDD).unwrap();
            assert_eq!(memory.read_bytes(0x1F00, 4).unwrap(), [0xDD, 0xCC, 0xBB, 0xAA]);
            assert_eq!(memory.0.len(), 303);
        }
    }
}

#[cfg(test)]
mod calls_high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    #[test]
    fn every_function_has_one_argument_count() {
        for name in [
            "K32GetProcessMemoryInfo", "WSAIoctl", "GetGraphicsMode",
            "GetConsoleScreenBufferInfo", "GetLastInputInfo", "DwmExtendFrameIntoClientArea",
            "GetErrorInfo", "SetProcessShutdownParameters", "GetVolumePathNameW", "CoInitializeSecurity",
            "K32QueryWorkingSet", "RegisterPowerSettingNotification", "EnumDisplaySettingsW", "GetUserGeoID",
            "GetLogicalProcessorInformation", "GetGeoInfoW", "CreateMemoryResourceNotification",
            "WTSRegisterSessionNotification", "RegisterTouchWindow",
            "InSendMessageEx", "ImmGetDescriptionW", "GetRandomRgn", "GetICMProfileW",
            "GdiFlush",
        ] {
            if name == "WSAIoctl" {
                continue; // WS2_32's own (winsock)
            }
            assert!(super::arg_count(name).is_some(), "{name}");
        }
        assert_eq!(super::arg_count("CoInitializeSecurity"), Some(9));
        // The network's and CRYPT32's (InternetQueryOptionW, DnsQuery_A,
        // CertOpenStore, ...) are counted by their leaves: `otw-vm`'s
        // `leaves::tests` (#405).
    }
}
