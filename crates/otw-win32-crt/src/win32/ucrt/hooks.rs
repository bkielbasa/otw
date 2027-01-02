//! CRT per-process state (`CrtProcessState` in `SharedState::ext`) and
//! the [`CrtHooks`] + [`Dll`] implementation registered with the core
//! (#2821).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, DataImport, Native};
use crate::win32::cxx::Cxx32;
use crate::win32::dlls::crt_hooks::{register_crt, CrtHooks};
use crate::win32::dlls::Dll;
use crate::win32::msvcrt::WideGlobals;
use crate::win32::msvcrt20::{clib::CrtTables, CrtGlobals};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, SharedState};

/// All per-process C and C++ runtime state kept in `SharedState::ext`.
#[derive(Debug, Default)]
pub struct CrtProcessState {
    pub crt: CrtGlobals,
    pub msvcrt: WideGlobals,
    pub crt_tables: CrtTables,
    pub ucrt: super::State,
    pub cxx32: Cxx32,
}

/// Whether `ucrt::State` has adopted the parent's descriptors in `ctx`.
pub fn is_adopted(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().ext.find::<CrtProcessState>().is_some_and(|s| s.ucrt.adopted)
}

struct CrtHooksImpl;

static HOOKS: CrtHooksImpl = CrtHooksImpl;

impl CrtHooks for CrtHooksImpl {
    fn fast_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &Args) -> Option<ApiOutcome> {
        if super::inherit::block_ends_start_up(ctx) {
            return None;
        }
        crate::win32::crt_heap64::call(ctx, memory, dll, name, args)
            .or_else(|| crate::win32::crt_math64::call(memory, dll, name, args))
            .or_else(|| crate::win32::crt_getc::call(ctx, memory, dll, name, args))
    }

    fn ucrt_starting(&self, ctx: &ApiContext) -> Option<u32> {
        super::inherit::start_up(ctx)
    }

    fn getc_take_back(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        super::getc_window::take_back(ctx, memory);
    }

    fn getc_call_over(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, runtime: bool) {
        super::getc_window::call_over(ctx, memory, runtime);
    }

    fn getc_runtime_call(&self, ctx: &ApiContext, dll: &str) -> bool {
        super::getc_window::runtime_call(ctx, dll)
    }

    fn program_call_enter(&self, ctx: &ApiContext, thread: u32) -> bool {
        super::invalid::set(ctx, thread, false)
    }

    fn program_call_leave(&self, ctx: &ApiContext, thread: u32, before: bool) {
        super::invalid::set(ctx, thread, before);
    }

    fn msvcrt_fills_at_first_call(&self, name: &str) -> bool {
        crate::win32::msvcrt::fills_at_first_call(name)
    }

    fn msvcrt_data_import(&self, name: &str) -> Option<DataImport> {
        crate::win32::msvcrt::data_import(name)
    }

    fn msvcrt_variable(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
        crate::win32::msvcrt::variable(ctx, memory, name)
    }

    fn msvcrt_native_address(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str) -> Option<u32> {
        crate::win32::msvcrt::native_address(ctx, memory, dll, name)
    }

    fn ucrt_native_x86(&self, name: &str) -> Option<Native> {
        super::x86::native(name)
    }

    fn msvcrt_native_x86(&self, dll: &str, name: &str) -> Option<Native> {
        crate::win32::msvcrt::x87_native(dll, name)
            .or_else(|| crate::win32::msvcrt::leaf_native(dll, name))
            .or_else(|| crate::win32::msvcrt::thiscall_native(dll, name))
    }

    fn ntdll_crt_native_x86(&self, dll: &str, name: &str) -> Option<Native> {
        crate::win32::ntdll_crt::native_x86(dll, name)
    }

    fn ucrt_native_x64(&self, name: &str) -> Option<Native> {
        let code = super::native_x64(name)?;
        Some(Native { code, slow: super::native_x64_slow(name) })
    }

    fn msvcrt_native_x64(&self, name: &str) -> Option<Native> {
        let code = crate::win32::msvcrt64::native_x64(name)?;
        Some(Native { code, slow: super::native_x64_slow(name) })
    }

    fn native_x64_unwind(&self, code: &[u8]) -> Option<u32> {
        super::native_x64_unwind(code)
    }

    fn thread_exited(&self, ctx: &ApiContext, thread: u32) {
        super::thread_exited(ctx, thread);
    }

    fn msvcrt_process_ends(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        super::msvcrt_process_ends(ctx, memory);
    }

    fn flush_streams(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        super::flush_streams(ctx, memory);
    }

    fn forget_log_stream(&self, ctx: &ApiContext) {
        super::forget_log_stream(ctx);
    }

    fn take_signal_handler(&self, ctx: &ApiContext, signal: u32) -> Option<u64> {
        super::runtime::take_signal_handler(ctx, signal)
    }

    fn in_msvcrt_call(&self, ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
        super::invalid::is_msvcrt(ctx, memory)
    }

    fn cxx_processing_throw(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, delta: i32) {
        super::cxx_helpers::count(ctx, memory, delta);
    }

    fn exchange_current_exception(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, context: u64) -> (u64, u64) {
        super::exchange_current_exception(ctx, memory, record, context)
    }

    fn terminate_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<ApiOutcome> {
        super::call(ctx, memory, "terminate", &[])
    }
}

pub fn register_hooks() {
    register_crt(&HOOKS);
}

pub struct CrtDll;

pub static DLL: CrtDll = CrtDll;

impl Dll for CrtDll {
    fn name(&self) -> &'static str {
        "crt"
    }

    fn order(&self) -> u8 {
        5
    }

    fn reset_for_process(&self, shared: &mut SharedState) {
        if let Some(ext) = shared.ext.find_mut::<CrtProcessState>() {
            ext.crt = CrtGlobals::default();
            ext.crt_tables = CrtTables::default();
            ext.cxx32.clear();
        }
    }

    fn ucrt_arg_count32(&self, name: &str) -> Option<usize> {
        super::x86::arg_count(name)
    }

    fn ucrt_call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
        self.ucrt_arg_count32(name)?;
        if let Some(code) = super::inherit::start_up(ctx) {
            return Some(ApiOutcome { exit_code: Some(code), ..ApiOutcome::cdecl(0) });
        }
        super::x86::call(ctx, memory, name, args)
    }

    fn ucrt_arg_count64(&self, name: &str) -> Option<usize> {
        super::arg_count64(name)
    }

    fn ucrt_call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
        let count = self.ucrt_arg_count64(name)?;
        if let Some(code) = super::inherit::start_up(ctx) {
            return Some(ApiOutcome { exit_code: Some(code), ..ApiOutcome::wide(0, count) });
        }
        super::call64(ctx, memory, name, args)
    }

    fn msvcrt_arg_count32(&self, name: &str) -> Option<usize> {
        crate::win32::msvcrt::arg_count(name)
    }

    fn msvcrt_call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, args: &[u32]) -> Option<ApiOutcome> {
        crate::win32::msvcrt::call(ctx, memory, name, args)
    }

    fn msvcrt_arg_count64(&self, name: &str) -> Option<usize> {
        crate::win32::msvcrt64::arg_count(name)
    }

    fn msvcrt_call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
        crate::win32::msvcrt64::call(ctx, memory, name, args)
    }

    fn ntdll_crt_serves32(&self, dll: &str, name: &str) -> bool {
        crate::win32::ntdll_crt::serves32(dll, name)
    }

    fn ntdll_crt_arg_count32(&self, name: &str) -> Option<usize> {
        crate::win32::ntdll_crt::arg_count32(name)
    }

    fn ntdll_crt_call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
        crate::win32::ntdll_crt::call32(ctx, memory, name, args)
    }

    fn ntdll_crt_serves64(&self, dll: &str, name: &str) -> bool {
        crate::win32::ntdll_crt::serves64(dll, name)
    }

    fn ntdll_crt_only_x86(&self, dll: &str, name: &str) -> bool {
        crate::win32::ntdll_crt::only_x86(dll, name)
    }

    fn ntdll_crt_arg_count64(&self, name: &str) -> Option<usize> {
        crate::win32::ntdll_crt::arg_count64(name)
    }

    fn ntdll_crt_call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
        crate::win32::ntdll_crt::call64(ctx, memory, name, args)
    }

    fn msvcrt20_arg_count(&self, name: &str) -> Option<usize> {
        crate::win32::msvcrt20::arg_count(name)
    }

    fn msvcrt20_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, args: &[u32]) -> Option<ApiOutcome> {
        crate::win32::msvcrt20::dispatch(ctx, memory, name, args)
    }
}
