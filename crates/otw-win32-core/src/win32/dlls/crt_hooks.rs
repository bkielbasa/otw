//! C and C++ runtime hooks registered with the Win32 core (#2821): how
//! the core's call entry/exit, loader, native thunks, thread/process
//! lifecycle, x64 C++ frame handler, and console interact with the CRT
//! leaf without naming `win32::ucrt` or `win32::msvcrt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::OnceLock;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, DataImport, Native};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

pub trait CrtHooks: Sync {
    fn fast_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &Args) -> Option<ApiOutcome> { None }
    fn ucrt_starting(&self, _ctx: &ApiContext) -> Option<u32> { None }
    fn getc_take_back(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory) {}
    fn getc_call_over(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _runtime: bool) {}
    fn getc_runtime_call(&self, _ctx: &ApiContext, _dll: &str) -> bool { false }
    fn program_call_enter(&self, _ctx: &ApiContext, _thread: u32) -> bool { false }
    fn program_call_leave(&self, _ctx: &ApiContext, _thread: u32, _before: bool) {}
    fn msvcrt_fills_at_first_call(&self, _name: &str) -> bool { false }
    fn msvcrt_data_import(&self, _name: &str) -> Option<DataImport> { None }
    fn msvcrt_variable(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _name: &str) -> Option<u32> { None }
    fn msvcrt_native_address(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _dll: &str, _name: &str) -> Option<u32> { None }
    fn ucrt_native_x86(&self, _name: &str) -> Option<Native> { None }
    fn msvcrt_native_x86(&self, _dll: &str, _name: &str) -> Option<Native> { None }
    fn ntdll_crt_native_x86(&self, _dll: &str, _name: &str) -> Option<Native> { None }
    fn ucrt_native_x64(&self, _name: &str) -> Option<Native> { None }
    fn msvcrt_native_x64(&self, _name: &str) -> Option<Native> { None }
    fn native_x64_unwind(&self, _code: &[u8]) -> Option<u32> { None }
    fn thread_exited(&self, _ctx: &ApiContext, _thread: u32) {}
    fn msvcrt_process_ends(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory) {}
    fn flush_streams(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory) {}
    fn forget_log_stream(&self, _ctx: &ApiContext) {}
    fn take_signal_handler(&self, _ctx: &ApiContext, _signal: u32) -> Option<u64> { None }
    fn in_msvcrt_call(&self, _ctx: &ApiContext, _memory: &dyn GuestMemory) -> bool { false }
    fn cxx_processing_throw(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _delta: i32) {}
    fn exchange_current_exception(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _record: u64, _context: u64) -> (u64, u64) { (0, 0) }
    fn terminate_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory) -> Option<ApiOutcome> { None }
}

pub struct NoCrtHooks;

impl CrtHooks for NoCrtHooks {}

static CRT_HOOKS: OnceLock<&'static dyn CrtHooks> = OnceLock::new();

pub fn register_crt(hooks: &'static dyn CrtHooks) {
    let _ = CRT_HOOKS.set(hooks);
}

pub fn crt() -> &'static dyn CrtHooks {
    CRT_HOOKS.get().copied().unwrap_or(&NoCrtHooks)
}

/// Guard marking that `thread` is in a program call of its own (not inside
/// MSVCRT's call on `thread`, #2481), restoring the previous mark on drop.
pub struct ProgramCallMark<'a> {
    ctx: &'a ApiContext,
    thread: u32,
    before: bool,
}

impl Drop for ProgramCallMark<'_> {
    fn drop(&mut self) {
        crt().program_call_leave(self.ctx, self.thread, self.before);
    }
}

pub fn program_call(ctx: &ApiContext, thread: u32) -> ProgramCallMark<'_> {
    let before = crt().program_call_enter(ctx, thread);
    ProgramCallMark { ctx, thread, before }
}
