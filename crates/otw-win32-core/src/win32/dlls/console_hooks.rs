#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::OnceLock;
use crate::win32::{ApiContext, GuestMemory};
use crate::win32::console_base::Waiting;

pub trait ConsoleHooks: Sync {
    fn is_console(&self, _ctx: &ApiContext, _handle: u32) -> bool { false }
    fn is_screen(&self, _pid: u32, _handle: u32) -> bool { false }
    fn input_of(&self, _pid: u32, _handle: u32) -> Option<u32> { None }
    fn is_synchronous_console(&self, _ctx: &ApiContext, _handle: u32) -> bool { false }
    fn is_port_bound(&self, _ctx: &ApiContext, _handle: u32) -> bool { false }
    fn set_port_bound(&self, _ctx: &ApiContext, _handle: u32) {}
    fn condrv_rooted(&self, _ctx: &ApiContext, _root: u32, _name: &str) -> Option<String> { None }
    fn condrv_open(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _native: &str, _attributes: u64) -> Option<Result<u32, u32>> { None }
    fn condrv_serves(&self, _ctx: &ApiContext, _handle: u32) -> bool { false }
    fn condrv_hpcon(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _value: u64) -> Option<u64> { None }
    fn write_std(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _which: u32, _bytes: &[u8]) -> bool { false }
    fn write_bytes(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _handle: u32, _bytes: &[u8]) -> Option<usize> { None }
    fn read_std(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, _len: usize) -> Option<Option<Vec<u8>>> { None }
    fn reads_console(&self, _ctx: &ApiContext) -> bool { false }
    fn has_ready(&self, _ctx: &ApiContext) -> bool { false }
    fn poll(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory) -> Option<u32> { None }
    fn any_off_cpu(&self) -> bool { false }
    fn in_wait(&self, ctx: &ApiContext, thread: u32) -> bool { ctx.shared.borrow().sync.in_console_read(thread, false) }
    fn left(&self, _ctx: &ApiContext, _thread: u32) {}
    fn after_call(&self, _ctx: &ApiContext, _memory: &dyn GuestMemory, _name: Option<&str>) {}
    fn over(&self, _pid: u32, _thread: u32, _waiting: Waiting) -> bool { true }
    fn end_read(&self, _pid: u32, _thread: u32) {}
    fn input_waiting(&self, _console: u32) -> bool { false }
    fn cancel_reads(&self, _ctx: &ApiContext, _handle: Option<u32>, _thread: Option<u32>) -> bool { false }
    fn pipe_written(&self, _pipe: u64, _side: usize) {}
    fn child_created(&self, _parent: u32, _child: u32, _flags: u32, _hidden: bool, _title: Option<String>) {}
    fn child_in_pseudo_console(&self, _child: u32, _hpcon: u64) {}
    fn process_ended(&self, _pid: u32) {}
    fn thread_ended(&self, _pid: u32, _thread: u32) {}
    fn group_of(&self, pid: u32) -> u32 { pid }
    fn raise_to(&self, _pid: u32, _event: u32) -> bool { false }
}

pub struct NoConsoleHooks;

impl ConsoleHooks for NoConsoleHooks {}

static CONSOLE_HOOKS: OnceLock<&'static dyn ConsoleHooks> = OnceLock::new();

pub fn register_console(hooks: &'static dyn ConsoleHooks) {
    let _ = CONSOLE_HOOKS.set(hooks);
}

pub fn console() -> &'static dyn ConsoleHooks {
    CONSOLE_HOOKS.get().copied().unwrap_or(&NoConsoleHooks)
}
