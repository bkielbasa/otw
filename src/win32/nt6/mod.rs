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

mod alloc2;
pub mod clr;
mod com;
mod crypt;
pub mod display;
pub mod gdiplus;
mod geo;
mod inet;
mod iphlp;
mod kernel;
mod locale_names;
mod net;
mod nls;
mod path;
mod process;
mod sspi;
mod minidump;
mod ui10;
mod urlmon;
pub mod win10;
mod winhttp;
mod wintrust;

pub use display::set_graphics_mode;
pub use process::Counters;
pub use inet::FUNCTIONS as INET_FUNCTIONS;
pub use wintrust::FUNCTIONS as TRUST_FUNCTIONS;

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
    /// Windows registered for session notifications.
    pub sessions: HashSet<u32>,
    /// IP Helper change notifications: handle to (callback, context).
    pub ip_changes: HashMap<u32, (u64, u64)>,
    /// CoInitializeSecurity was called.
    pub com_security: bool,
    /// Each thread's COM error object (SetErrorInfo).
    pub error_info: HashMap<u32, u32>,
    /// Open certificate stores.
    pub stores: HashSet<u32>,
    /// AddDllDirectory's cookies handed out.
    pub dll_directories: u32,
    /// Function tables looked up through a callback
    /// (RtlInstallFunctionTableCallback).
    pub table_callbacks: Vec<clr::TableCallback>,
    /// GDI+'s objects.
    pub gdiplus: gdiplus::State,
    /// URLMON's feature controls the process set.
    pub features: urlmon::Features,
    /// CoIncrementMTAUsage's cookies held, and how many were handed out.
    pub mta_usage: HashSet<u32>,
    pub mta_cookies: u32,
    /// Input scopes set for windows (SetInputScopes).
    pub input_scopes: HashMap<u32, Vec<u32>>,
    /// A 32-bit process's DEP (SetProcessDEPPolicy), once asked or set.
    pub dep: Option<win10::Dep>,
    /// WinINet's handles (sessions, connections, requests).
    pub inet: crate::win32::inet::handles::Handles,
    /// WinVerifyTrust's results, signed messages and their certificates.
    pub trust: wintrust::State,
}

/// IP Helper, DNS and WinHTTP's proxy functions (`iphlp`, `net`,
/// `winhttp`), for the 32-bit programs' list (`NT6_FOR_32_BIT`): they write
/// their results in the process's layout (`GuestMemory::ptr_size`).
pub fn is_network_function(name: &str) -> bool {
    net::arg_count(name).is_some() || iphlp::arg_count(name).is_some() || winhttp::arg_count(name).is_some()
}

pub fn arg_count(name: &str) -> Option<usize> {
    process::arg_count(name)
        .or_else(|| geo::arg_count(name))
        .or_else(|| display::arg_count(name))
        .or_else(|| inet::arg_count(name))
        .or_else(|| net::arg_count(name))
        .or_else(|| iphlp::arg_count(name))
        .or_else(|| winhttp::arg_count(name))
        .or_else(|| wintrust::arg_count(name))
        .or_else(|| crypt::arg_count(name))
        .or_else(|| com::arg_count(name))
        .or_else(|| path::arg_count(name))
        .or_else(|| sspi::arg_count(name))
        .or_else(|| kernel::arg_count(name))
        .or_else(|| clr::arg_count(name))
        .or_else(|| nls::arg_count(name))
        .or_else(|| urlmon::arg_count(name))
        .or_else(|| win10::arg_count(name))
        .or_else(|| ui10::arg_count(name))
        .or_else(|| minidump::arg_count(name))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let mut a = args.to_vec();
    a.resize(count.max(args.len()), 0);
    if name == "RaiseFailFastException" {
        return Some(clr::fail_fast(memory, a[0] as u32));
    }
    if name == "BaseThreadInitThunk" {
        return win10::thread_returned(ctx, memory, a[0]);
    }
    let value = process::call(ctx, memory, name, &a)
        .or_else(|| geo::call(ctx, memory, name, &a))
        .or_else(|| display::call(ctx, memory, name, &a))
        .or_else(|| inet::call(ctx, memory, name, &a))
        .or_else(|| net::call(ctx, memory, name, &a))
        .or_else(|| iphlp::call(ctx, memory, name, &a))
        .or_else(|| winhttp::call(ctx, memory, name, &a))
        .or_else(|| wintrust::call(ctx, memory, name, &a))
        .or_else(|| crypt::call(ctx, memory, name, &a))
        .or_else(|| com::call(ctx, memory, name, &a))
        .or_else(|| path::call(ctx, memory, name, &a))
        .or_else(|| sspi::call(ctx, memory, name, &a))
        .or_else(|| kernel::call(ctx, memory, name, &a))
        .or_else(|| clr::call(ctx, memory, name, &a))
        .or_else(|| nls::call(ctx, memory, name, &a))
        .or_else(|| urlmon::call(ctx, memory, name, &a))
        .or_else(|| win10::call(ctx, memory, name, &a))
        .or_else(|| ui10::call(ctx, memory, name, &a))
        .or_else(|| minidump::call(ctx, memory, name, &a))?;
    Some(ApiOutcome::wide(value, count))
}

/// Call another of the subsystem's functions (32-bit arguments).
fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// Fail with `code` as the last error: FALSE / NULL.
fn fail(ctx: &ApiContext, code: u32) -> u64 {
    set_error(ctx, code);
    0
}

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

fn new_handle(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow_mut().alloc_handle()
}

/// Text in UTF-16 or ANSI, terminated, at `va`.
fn write_text(memory: &mut dyn GuestMemory, va: u32, text: &str, wide: bool) {
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide(memory, va, &units, true);
    } else {
        let mut bytes = crate::win32::unicode::string_to_ansi(text);
        bytes.push(0);
        let _ = memory.write_bytes(va, &bytes);
    }
}

fn read_text(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr(memory, va)).into_owned()
    }
}

/// The length of `text` in the units a W (UTF-16) or A function counts.
fn text_units(text: &str, wide: bool) -> u32 {
    if wide { text.encode_utf16().count() as u32 } else { crate::win32::unicode::string_to_ansi(text).len() as u32 }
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

#[cfg(test)]
pub(crate) mod testing {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::win32::{ApiContext, GuestMemory};

    /// Memory anywhere, made as it is written, of a 32- or 64-bit process.
    pub struct Sparse(pub std::collections::BTreeMap<u32, u8>, pub u32);

    impl Sparse {
        pub fn new(ptr_size: u32) -> Self {
            Self(Default::default(), ptr_size)
        }
    }

    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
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
    }

    impl Calls {
        pub fn new(memory: Sparse) -> Self {
            Self { memory, calls: Vec::new(), result: 0, threads: Vec::new(), next_region: 0x3000_0000, arm64: false }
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
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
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
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    #[test]
    fn every_function_has_one_argument_count() {
        for name in [
            "K32GetProcessMemoryInfo", "InternetQueryOptionW", "WSAIoctl", "GetGraphicsMode", "DnsQuery_A",
            "GetConsoleScreenBufferInfo", "CertOpenStore", "GetLastInputInfo", "DwmExtendFrameIntoClientArea",
            "GetErrorInfo", "SetProcessShutdownParameters", "GetVolumePathNameW", "CoInitializeSecurity",
            "K32QueryWorkingSet", "RegisterPowerSettingNotification", "EnumDisplaySettingsW", "GetUserGeoID",
            "GetLogicalProcessorInformation", "GetGeoInfoW", "CreateMemoryResourceNotification",
            "WTSRegisterSessionNotification", "InternetGetConnectedStateExW", "RegisterTouchWindow",
            "InSendMessageEx", "NotifyIpInterfaceChange", "ImmGetDescriptionW", "GetRandomRgn", "GetICMProfileW",
            "GdiFlush",
        ] {
            if name == "WSAIoctl" {
                continue; // WS2_32's own (winsock)
            }
            assert!(super::arg_count(name).is_some(), "{name}");
        }
        assert_eq!(super::arg_count("CoInitializeSecurity"), Some(9));
        assert_eq!(super::arg_count("DnsQuery_A"), Some(6));
        assert_eq!(super::arg_count("NotifyIpInterfaceChange"), Some(5));
    }
}
