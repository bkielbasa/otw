use std::string::String;
use std::vec::Vec;
#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::dlls::{ConsoleHooks, Dll};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};
use crate::kernel::syscall::Args;

pub struct ConsoleHooksImpl;

impl ConsoleHooks for ConsoleHooksImpl {
    fn is_console(&self, ctx: &ApiContext, handle: u32) -> bool { super::is_console(ctx, handle) }
    fn is_screen(&self, pid: u32, handle: u32) -> bool { super::is_screen(pid, handle) }
    fn input_of(&self, pid: u32, handle: u32) -> Option<u32> { super::input_of(pid, handle) }
    fn is_synchronous_console(&self, ctx: &ApiContext, handle: u32) -> bool { super::is_synchronous_console(ctx, handle) }
    fn is_port_bound(&self, ctx: &ApiContext, handle: u32) -> bool { super::is_port_bound(ctx, handle) }
    fn set_port_bound(&self, ctx: &ApiContext, handle: u32) { super::set_port_bound(ctx, handle) }
    fn condrv_rooted(&self, ctx: &ApiContext, root: u32, name: &str) -> Option<String> { super::condrv::rooted(ctx, root, name) }
    fn condrv_open(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, native: &str, attributes: u64) -> Option<Result<u32, u32>> { super::condrv::open(ctx, memory, native, attributes) }
    fn condrv_serves(&self, ctx: &ApiContext, handle: u32) -> bool { super::condrv::serves(ctx, handle) }
    fn condrv_hpcon(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, value: u64) -> Option<u64> { super::condrv::hpcon(ctx, memory, value) }
    fn write_std(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, which: u32, bytes: &[u8]) -> bool { super::write_std(ctx, memory, which, bytes) }
    fn write_bytes(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, bytes: &[u8]) -> Option<usize> { super::write_bytes(ctx, memory, handle, bytes) }
    fn read_std(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, len: usize) -> Option<Option<Vec<u8>>> { super::read_std(ctx, memory, len) }
    fn reads_console(&self, ctx: &ApiContext) -> bool { super::reads_console(ctx) }
    fn has_ready(&self, ctx: &ApiContext) -> bool { super::has_ready(ctx) }
    fn poll(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> { super::poll(ctx, memory) }
    fn any_off_cpu(&self) -> bool { super::reads::any_off_cpu() }
    fn in_wait(&self, ctx: &ApiContext, thread: u32) -> bool { ctx.shared.borrow().sync.in_console_read(thread, false) }
    fn left(&self, ctx: &ApiContext, thread: u32) { super::reads::left(ctx, thread) }
    fn after_call(&self, ctx: &ApiContext, memory: &dyn GuestMemory, name: Option<&str>) { super::reads::after_call(ctx, memory, name) }
    fn over(&self, pid: u32, thread: u32, waiting: crate::win32::console_base::Waiting) -> bool { super::reads::over(pid, thread, waiting) }
    fn end_read(&self, pid: u32, thread: u32) { super::cancel::end(pid, thread); }
    fn input_waiting(&self, console: u32) -> bool { super::input_waiting(console) }
    fn cancel_reads(&self, ctx: &ApiContext, handle: Option<u32>, thread: Option<u32>) -> bool { super::cancel::cancel_reads(ctx, handle, thread) }
    fn pipe_written(&self, pipe: u64, side: usize) { super::pseudo::pipe_written(pipe, side) }
    fn child_created(&self, parent: u32, child: u32, flags: u32, hidden: bool, title: Option<String>) { super::child_created(parent, child, flags, hidden, title) }
    fn child_in_pseudo_console(&self, child: u32, hpcon: u64) { super::child_in_pseudo_console(child, hpcon) }
    fn process_ended(&self, pid: u32) { super::process_ended(pid) }
    fn thread_ended(&self, pid: u32, thread: u32) { super::reads::thread_ended(pid, thread) }
    fn group_of(&self, pid: u32) -> u32 { super::groups::group_of(pid) }
    fn raise_to(&self, pid: u32, event: u32) -> bool { super::raise_to(pid, event) }
}

pub struct ConsoleDll;

impl Dll for ConsoleDll {
    fn name(&self) -> &'static str { "console" }
    
    fn console_intercepts(&self, name: &str) -> bool {
        super::intercepts(name)
    }
    
    fn console_arg_count(&self, name: &str) -> Option<usize> {
        super::arg_count(name)
    }
    
    fn console_call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &Args) -> Option<ApiOutcome> {
        super::call32(ctx, memory, name, args)
    }
    
    fn console_call_any(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
        super::call_any(ctx, memory, name, args)
    }
    
    fn console_has_pending(&self) -> bool {
        super::has_pending()
    }
    
    fn ucrt_conio_arg_count(&self, name: &str) -> Option<usize> {
        super::conio::arg_count(name)
    }
    
    fn ucrt_conio_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
        super::conio::call(ctx, memory, name, args)
    }
    
    fn system_program_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
        if name == "OTW_Reg" {
            Some(super::reg_program::run(ctx, memory))
        } else {
            None
        }
    }
    
    fn window_proc(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_name: &str, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
        if proc_name == "OTW_ConsoleProc" {
            Some(super::host::window_proc(ctx, memory, hwnd, msg, wparam, lparam))
        } else {
            None
        }
    }
}

pub static DLL: ConsoleDll = ConsoleDll;

pub fn register_hooks() {
    static HOOKS: ConsoleHooksImpl = ConsoleHooksImpl;
    crate::win32::dlls::registry::register_console(&HOOKS);
}
