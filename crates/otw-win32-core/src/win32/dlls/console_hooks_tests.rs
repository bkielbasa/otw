use super::*;
use crate::win32::console_base::{Waiting, process_ended, std_handle_index, ends_process, calls};
use crate::win32::{ApiContext};

#[test]
fn unregistered_console_hooks_return_safe_defaults() {
    let hooks = registry::console();
    let mut mem = crate::win32::nt6::testing::Sparse::new(4);
    let ctx = ApiContext::default();
    
    assert_eq!(hooks.is_console(&ctx, 0), false);
    assert_eq!(hooks.group_of(42), 42);
    assert_eq!(hooks.over(42, 1, Waiting { console: 0, wants: crate::win32::console_base::Wants::Bytes }), true);
    assert_eq!(hooks.in_wait(&ctx, 1), false);
    assert_eq!(hooks.condrv_serves(&ctx, 0), false);
    
    assert_eq!(hooks.read_std(&ctx, &mut mem, 0), None);
    assert_eq!(hooks.write_bytes(&ctx, &mut mem, 0, &[]), None);
    assert_eq!(hooks.poll(&ctx, &mut mem), None);
    
    assert_eq!(hooks.write_std(&ctx, &mut mem, 0, &[]), false);
    assert_eq!(hooks.reads_console(&ctx), false);
    assert_eq!(hooks.has_ready(&ctx), false);
    assert_eq!(hooks.any_off_cpu(), false);
    assert_eq!(hooks.input_waiting(0), false);
    assert_eq!(hooks.cancel_reads(&ctx, None, None), false);
    assert_eq!(hooks.raise_to(42, 0), false);
}

struct EmptyDll;
impl Dll for EmptyDll {
    fn name(&self) -> &'static str { "empty" }
}

#[test]
fn default_dll_claims_no_console_or_system_program_hooks() {
    let dll = EmptyDll;
    let ctx = ApiContext::default();
    let mut mem = crate::win32::nt6::testing::Sparse::new(4);
    
    assert_eq!(dll.console_intercepts("AllocConsole"), false);
    assert_eq!(dll.console_arg_count("AllocConsole"), None);
    assert_eq!(dll.console_call32(&ctx, &mut mem, "AllocConsole", &crate::kernel::syscall::Args::new(vec![], false)), None);
    assert_eq!(dll.console_call_any(&ctx, &mut mem, "AllocConsole", &[]), None);
    assert_eq!(dll.console_has_pending(), false);
    assert_eq!(dll.ucrt_conio_arg_count("test"), None);
    assert_eq!(dll.ucrt_conio_call(&ctx, &mut mem, "test", &[]), None);
    assert_eq!(dll.system_program_call(&ctx, &mut mem, "OTW_Reg"), None);
}

#[test]
fn console_base_std_handles_and_calls_replay_standalone() {
    assert_eq!(std_handle_index(crate::win32::console_base::STD_HANDLES[0]), Some(0));
    assert_eq!(crate::win32::console_base::STD_HANDLES, [0x0CC0_0004, 0x0CC0_0008, 0x0CC0_000C]);
    assert_eq!(ends_process(crate::win32::console_base::CTRL_CLOSE_EVENT), true);
    assert_eq!(crate::win32::console_base::key_of(5), (12 << 56) | 5);
    
    let ctx = ApiContext::default();
    let mut mem = crate::win32::nt6::testing::Sparse::new(4);
    let (_, left) = calls::whole(&ctx, &mut mem, "test", &[], |_, again| {
        assert_eq!(again, false);
    });
    assert_eq!(left, calls::Left::Done);
    
    process_ended(42);
}

#[test]
fn registered_console_hooks_and_dll_forward_calls() {
    assert_eq!(crate::win32::console::DLL.console_arg_count("AllocConsole"), Some(0));
    assert_eq!(crate::win32::console::DLL.console_intercepts("AllocConsole"), true);
}

#[test]
fn stage_console_and_window_proc_route_through_registry() {
    assert_eq!(crate::win32::route::Stage::Console.serves("KERNEL32.dll", &crate::kernel::pe::ImportName::named("AllocConsole")), true);
    let ctx = crate::win32::ApiContext::default();
    let mut mem = crate::win32::nt6::testing::Sparse::new(4);
    assert!(crate::win32::dlls::registry::window_proc(&ctx, &mut mem, "OTW_ConsoleProc", 0, 0, 0, 0).is_some());
}
