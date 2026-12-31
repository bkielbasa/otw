use super::*;
use crate::kernel::memory::FullRegisters;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{crt_base, ApiContext, GuestMemory, GuestMemoryAt};

#[test]
fn unregistered_crt_hooks_return_safe_defaults() {
    let hooks: &dyn crt_hooks::CrtHooks = &crt_hooks::NoCrtHooks;
    let ctx = ApiContext::default();
    let mut mem = Sparse::new(8);
    let import = ImportName::ByName("malloc".into());
    let args = Args::new(vec![16], true);

    assert_eq!(hooks.fast_call(&ctx, &mut mem, "ucrtbase.dll", &import, &args), None);
    hooks.getc_take_back(&ctx, &mut mem);
    hooks.getc_call_over(&ctx, &mut mem, false);
    assert!(!hooks.getc_runtime_call(&ctx, "ucrtbase.dll"));
    assert!(!hooks.program_call_enter(&ctx, 1));
    hooks.program_call_leave(&ctx, 1, false);
    assert!(!hooks.msvcrt_fills_at_first_call("_osver"));
    assert_eq!(hooks.msvcrt_data_import("_acmdln"), None);
    assert_eq!(hooks.msvcrt_variable(&ctx, &mut mem, "_acmdln"), None);
    assert_eq!(hooks.msvcrt_native_address(&ctx, &mut mem, "msvcrt.dll", "_ftol"), None);
    assert_eq!(hooks.ucrt_native_x86("sin"), None);
    assert_eq!(hooks.msvcrt_native_x86("msvcrt.dll", "sin"), None);
    assert_eq!(hooks.ntdll_crt_native_x86("ntdll.dll", "sin"), None);
    assert_eq!(hooks.ucrt_native_x64("strlen"), None);
    assert_eq!(hooks.msvcrt_native_x64("strlen"), None);
    assert_eq!(hooks.native_x64_unwind(&[0xC3]), None);
    hooks.thread_exited(&ctx, 1);
    hooks.msvcrt_process_ends(&ctx, &mut mem);
    hooks.flush_streams(&ctx, &mut mem);
    hooks.forget_log_stream(&ctx);
    assert_eq!(hooks.take_signal_handler(&ctx, 2), None);
    assert!(!hooks.in_msvcrt_call(&ctx, &mem));
    hooks.cxx_processing_throw(&ctx, &mut mem, 1);
    assert_eq!(hooks.exchange_current_exception(&ctx, &mut mem, 1, 2), (0, 0));
    assert_eq!(hooks.terminate_call(&ctx, &mut mem), None);
}

struct EmptyDll;
impl Dll for EmptyDll {
    fn name(&self) -> &'static str {
        "empty"
    }
}

#[test]
fn default_dll_claims_no_crt_methods() {
    let dll = EmptyDll;
    let ctx = ApiContext::default();
    let mut mem = Sparse::new(4);
    let strlen = ImportName::ByName("strlen".into());
    let atol = ImportName::ByName("atol".into());

    assert_eq!(dll.ucrt_arg_count32("strlen"), None);
    assert_eq!(dll.ucrt_call32(&ctx, &mut mem, "strlen", &[0]), None);
    assert_eq!(dll.ucrt_arg_count64("strlen"), None);
    assert_eq!(dll.ucrt_call64(&ctx, &mut mem, "strlen", &[0]), None);
    assert_eq!(dll.msvcrt_arg_count32("strlen"), None);
    assert_eq!(dll.msvcrt_call32(&ctx, &mut mem, &strlen, &[0]), None);
    assert_eq!(dll.msvcrt_arg_count64("strlen"), None);
    assert_eq!(dll.msvcrt_call64(&ctx, &mut mem, "strlen", &[0]), None);
    assert!(!dll.ntdll_crt_serves32("ntdll.dll", "strlen"));
    assert_eq!(dll.ntdll_crt_arg_count32("strlen"), None);
    assert_eq!(dll.ntdll_crt_call32(&ctx, &mut mem, "strlen", &[0]), None);
    assert!(!dll.ntdll_crt_serves64("ntdll.dll", "strlen"));
    assert!(!dll.ntdll_crt_only_x86("ntdll.dll", "_ftol"));
    assert_eq!(dll.ntdll_crt_arg_count64("strlen"), None);
    assert_eq!(dll.ntdll_crt_call64(&ctx, &mut mem, "strlen", &[0]), None);
    assert_eq!(dll.msvcrt20_arg_count("atol"), None);
    assert_eq!(dll.msvcrt20_call(&ctx, &mut mem, &atol, &[0]), None);
}

#[test]
fn crt_base_helpers_work_standalone() {
    assert!(crt_base::is_msvcrt("msvcrt.dll"));
    assert!(crt_base::is_msvcrt("MSVCRT"));
    assert!(!crt_base::is_msvcrt("MSVCR120.dll"));
    assert!(!crt_base::is_msvcrt("ucrtbase.dll"));
    assert!(!crt_base::is_msvcrt("kernel32.dll"));

    let line: Vec<u16> = "\"prog.exe\" \"hello world\" plain".encode_utf16().collect();
    let split: Vec<String> = crt_base::split_command_line(&line)
        .iter()
        .map(|part| String::from_utf16_lossy(part))
        .collect();
    assert_eq!(split, ["prog.exe", "hello world", "plain"]);

    assert_eq!(crt_base::upper_unit(b'a' as u16), b'A' as u16);
    assert_eq!(crt_base::lower_unit(b'Z' as u16), b'z' as u16);
    assert_eq!(crt_base::upper_unit(0x00E9), 0x00C9);
    assert_eq!(crt_base::lower_unit(0x00C9), 0x00E9);

    let mut mem = Sparse::new(8);
    mem.write_bytes_at(0x2000, b"hello\0world").unwrap();
    assert_eq!(crt_base::cstr(&mut mem, 0x2000), b"hello");
    assert_eq!(crate::win32::crt::text::scan_units(&mut mem, 0x2000, false, 16, |u| u == b'l' as u16), (2, Some(b'l' as u16)));

    let buf = 0x4000u64;
    mem.write_u64_at(buf + 0x10, 0x1111).unwrap();
    mem.write_u64_at(buf + 0x60, 0x2929).unwrap();
    mem.write_u64_at(buf + 0x68, 0x3030).unwrap();
    mem.write_u64_at(buf + 0x70, 0x4040).unwrap();
    mem.write_u32_at(buf + 0x78, 0x55).unwrap();
    mem.write_u32_at(buf + 0x7C, 0x66).unwrap();
    mem.write_u64_at(buf + 0x80, 0x7788_99AA).unwrap();

    let mut regs = FullRegisters::default();
    crt_base::restore_arm64_jump(&mut mem, buf, &mut regs);
    assert_eq!(regs.arm64_x[19], 0x1111);
    assert_eq!(regs.arm64_x[29], 0x2929);
    assert_eq!(regs.arm64_x[30], 0x3030);
    assert_eq!(regs.arm64_pc, 0x3030);
    assert_eq!(regs.arm64_sp, 0x4040);
    assert_eq!(regs.fpcr, 0x55);
    assert_eq!(regs.fpsr, 0x66);
    assert_eq!(u64::from_le_bytes(regs.v[8][..8].try_into().unwrap()), 0x7788_99AA);
}

#[test]
fn registered_crt_hooks_and_dll_forward_calls() {
    assert_eq!(crate::win32::ucrt::DLL.ucrt_arg_count64("strlen"), Some(1));
    assert_eq!(crate::win32::ucrt::DLL.msvcrt20_arg_count("atol"), Some(1));
    assert!(crate::win32::ucrt::DLL.ntdll_crt_serves64("ntdll.dll", "strlen"));
    assert!(!crate::win32::ucrt::DLL.ntdll_crt_serves64("ntdll.dll", "fopen"));

    assert_eq!(registry::ucrt_arg_count64("strlen"), Some(1));
    assert_eq!(registry::msvcrt20_arg_count("atol"), Some(1));
    assert!(registry::ntdll_crt_serves64("ntdll.dll", "strlen"));

    let ctx = ApiContext::default();
    let mem = Sparse::new(8);
    let hooks = registry::crt();

    assert!(!hooks.in_msvcrt_call(&ctx, &mem));
    assert!(!crate::win32::ucrt::hooks::is_adopted(&ctx));

    hooks.program_call_leave(&ctx, 1, true);
    assert!(hooks.in_msvcrt_call(&ctx, &mem));
    assert!(!crate::win32::ucrt::hooks::is_adopted(&ctx));

    {
        let _mark = registry::program_call(&ctx, 1);
        assert!(!hooks.in_msvcrt_call(&ctx, &mem));
        assert!(!crate::win32::ucrt::hooks::is_adopted(&ctx));
    }

    assert!(hooks.in_msvcrt_call(&ctx, &mem));
    assert!(!crate::win32::ucrt::hooks::is_adopted(&ctx));
}

#[test]
fn crt_stages_and_part_answers_route_through_registry() {
    use crate::win32::route::{self, Stage};

    let abs = ImportName::ByName("abs".into());
    let missing = ImportName::ByName("NoSuchCrtFunction".into());

    assert!(Stage::Ucrt.serves("ucrtbase.dll", &abs));
    assert!(Stage::Ucrt.serves("api-ms-win-crt-math-l1-1-0.dll", &abs));
    assert!(!Stage::Ucrt.serves("kernel32.dll", &abs));

    assert!(Stage::Msvcrt.serves("msvcrt.dll", &abs));
    assert!(!Stage::Msvcrt.serves("ucrtbase.dll", &abs));

    assert!(Stage::NtdllCrt64.serves("ntdll.dll", &abs));
    assert!(!Stage::NtdllCrt64.serves("ntdll.dll", &missing));
    assert!(Stage::NtdllCrt32.serves("ntdll.dll", &abs));
    assert!(!Stage::NtdllCrt32.serves("ntdll.dll", &missing));

    let (ctx64, mut mem64) = crate::win32::nt6::testing::x64();
    let (ctx32, mut mem32) = crate::win32::nt6::testing::x86();
    let minus_five = [(-5i32 as u32) as u64];

    assert_eq!(route::part_answers(Stage::Ucrt, &ctx64, &mut mem64, "ucrtbase.dll", &abs, &minus_five), Some(true));
    assert_eq!(route::part_answers(Stage::Ucrt, &ctx32, &mut mem32, "ucrtbase.dll", &abs, &minus_five), Some(true));
    assert_eq!(route::part_answers(Stage::Ucrt, &ctx64, &mut mem64, "ucrtbase.dll", &missing, &minus_five), Some(false));
    assert_eq!(route::part_answers(Stage::Ucrt, &ctx64, &mut mem64, "kernel32.dll", &abs, &minus_five), Some(false));

    assert_eq!(route::part_answers(Stage::Msvcrt, &ctx64, &mut mem64, "msvcrt.dll", &abs, &minus_five), Some(true));
    assert_eq!(route::part_answers(Stage::Msvcrt, &ctx32, &mut mem32, "msvcrt.dll", &abs, &minus_five), Some(true));
    assert_eq!(route::part_answers(Stage::Msvcrt, &ctx64, &mut mem64, "msvcrt.dll", &missing, &minus_five), Some(false));
    assert_eq!(route::part_answers(Stage::Msvcrt, &ctx64, &mut mem64, "kernel32.dll", &abs, &minus_five), Some(false));

    assert_eq!(route::part_answers(Stage::NtdllCrt64, &ctx64, &mut mem64, "ntdll.dll", &abs, &minus_five), Some(true));
    assert_eq!(route::part_answers(Stage::NtdllCrt64, &ctx64, &mut mem64, "ntdll.dll", &missing, &minus_five), Some(false));
    assert_eq!(route::part_answers(Stage::NtdllCrt64, &ctx64, &mut mem64, "kernel32.dll", &abs, &minus_five), Some(false));

    assert_eq!(route::part_answers(Stage::NtdllCrt32, &ctx32, &mut mem32, "ntdll.dll", &abs, &minus_five), Some(true));
    assert_eq!(route::part_answers(Stage::NtdllCrt32, &ctx32, &mut mem32, "ntdll.dll", &missing, &minus_five), Some(false));
    assert_eq!(route::part_answers(Stage::NtdllCrt32, &ctx32, &mut mem32, "kernel32.dll", &abs, &minus_five), Some(false));
}
