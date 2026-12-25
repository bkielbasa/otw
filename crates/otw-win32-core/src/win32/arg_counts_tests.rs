//! The argument counts the Win32 metadata showed wrong (#2127): a 32-bit
//! stdcall function pops its arguments' stack dwords, so the stack
//! pointer after the call is 4 past the return address plus 4 for each;
//! a 64-bit call reads one register or stack slot per argument.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::abi32::call_return;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86};
use crate::win32::{GuestMemory, GuestMemoryAt};

/// Where a 32-bit program's ESP is after its call of `dll!name` with
/// `args` on its stack, ESP at the return address at 0x0010_0000.
fn esp_after(dll: &str, name: &str, args: &[u32]) -> u64 {
    let (ctx, mut m) = x86();
    esp_after_in(&ctx, &mut m, dll, name, args)
}

fn esp_after_in(ctx: &crate::win32::ApiContext, m: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u64 {
    let import = ImportName::ByName(name.into());
    assert_eq!(SystemCalls::arg_count(ctx, dll, &import), Some(args.len()), "{dll}!{name}: the stack slots read");
    let outcome = SystemCalls::call(ctx, m, dll, &import, &Args::narrow(args), 0).unwrap_or_else(|| panic!("{dll}!{name} not handled"));
    call_return(0x0010_0000, &outcome).2
}

/// ESP after a call that pops `n` dwords.
fn popped(n: u64) -> u64 {
    0x0010_0000 + 4 + 4 * n
}

/// A 64-bit program's call's argument count.
fn count64(dll: &str, name: &str) -> Option<usize> {
    let (ctx, _) = x64();
    SystemCalls::arg_count64(&ctx, dll, &ImportName::ByName(name.into()))
}

#[test]
fn a_64_bit_value_by_value_is_two_slots_of_a_32_bit_call_and_one_argument_of_a_64_bit_one() {
    // CloseTrace(TRACEHANDLE), CoRevokeInitializeSpy(ULARGE_INTEGER),
    // SetXStateFeaturesMask(CONTEXT*, DWORD64).
    assert_eq!(esp_after("advapi32.dll", "CloseTrace", &[0x1234, 0]), popped(2));
    assert_eq!(esp_after("ole32.dll", "CoRevokeInitializeSpy", &[7, 0]), popped(2));
    assert_eq!(esp_after("kernel32.dll", "SetXStateFeaturesMask", &[0x2000, 3, 0]), popped(3));
    for (dll, name, count) in [
        ("advapi32.dll", "CloseTrace", 1),
        ("ole32.dll", "CoRevokeInitializeSpy", 1),
        ("kernel32.dll", "SetXStateFeaturesMask", 2),
        // The classic event tracing's (#58): the TRACEHANDLE first.
        ("advapi32.dll", "GetTraceEnableFlags", 1),
        ("advapi32.dll", "GetTraceEnableLevel", 1),
        ("advapi32.dll", "UnregisterTraceGuids", 1),
        ("advapi32.dll", "TraceEvent", 2),
    ] {
        assert_eq!(count64(dll, name), Some(count), "{dll}!{name}");
    }
    // Their 32-bit calls keep both halves.
    assert_eq!(esp_after("advapi32.dll", "TraceEvent", &[5, 0, 0x3000]), popped(3));
    assert_eq!(esp_after("advapi32.dll", "GetTraceEnableLevel", &[5, 0]), popped(2));
}

#[test]
fn the_kernels_processor_group_and_vectored_continue_calls_pop_their_own() {
    // GetActiveProcessorGroupCount(void) pops nothing; it had taken 4.
    assert_eq!(esp_after("kernel32.dll", "GetActiveProcessorGroupCount", &[]), popped(0));
    // GetCurrentProcessorNumberEx(PROCESSOR_NUMBER*) pops its pointer and
    // fills it (group 0, number 0): it had taken nothing and filled nothing.
    let (ctx, mut m) = x86();
    m.write_bytes(0x2000, &[0xAA; 4]).unwrap();
    assert_eq!(esp_after_in(&ctx, &mut m, "kernel32.dll", "GetCurrentProcessorNumberEx", &[0x2000]), popped(1));
    assert_eq!(m.read_bytes(0x2000, 4).unwrap(), [0; 4]);
    // RemoveVectoredContinueHandler(handle): one, as its Rtl form.
    assert_eq!(esp_after("kernel32.dll", "RemoveVectoredContinueHandler", &[0x1234]), popped(1));
}

#[test]
fn the_normalization_calls_pop_their_own() {
    let (ctx, mut m) = x86();
    m.write_bytes(0x2000, &[b'a', 0, 0, 0]).unwrap();
    // IsNormalizedString(form, text, length); NormalizeString(form, text,
    // length, out, its length): 3 and 5, not 5 and 6.
    assert_eq!(esp_after_in(&ctx, &mut m, "kernel32.dll", "IsNormalizedString", &[1, 0x2000, u32::MAX]), popped(3));
    assert_eq!(esp_after_in(&ctx, &mut m, "kernel32.dll", "NormalizeString", &[1, 0x2000, u32::MAX, 0x3000, 8]), popped(5));
    assert_eq!(m.read_bytes(0x3000, 4).unwrap(), [b'a', 0, 0, 0]);
    assert_eq!(count64("kernel32.dll", "NormalizeString"), Some(5));
}

#[test]
fn add_credentials_pops_its_eight() {
    for name in ["AddCredentialsW", "AddCredentialsA"] {
        assert_eq!(esp_after("secur32.dll", name, &[0; 8]), popped(8), "{name}");
        assert_eq!(count64("secur32.dll", name), Some(8), "{name}");
    }
}

#[test]
fn a_property_change_event_pops_its_two_variants_by_value() {
    // (provider, property, old VARIANT, new VARIANT): 1 + 1 + 4 + 4 on
    // x86; a 64-bit call passes the VARIANTs' addresses.
    assert_eq!(esp_after("uiautomationcore.dll", "UiaRaiseAutomationPropertyChangedEvent", &[0; 10]), popped(10));
    assert_eq!(count64("uiautomationcore.dll", "UiaRaiseAutomationPropertyChangedEvent"), Some(4));
}

#[test]
fn the_windows_runtime_calls_of_a_64_bit_program_read_their_own() {
    assert_eq!(count64("combase.dll", "RoInitialize"), Some(1));
    assert_eq!(count64("combase.dll", "WindowsCreateString"), Some(3));
    // WindowsCreateString(text, length, &string) writes the string.
    let (ctx, mut m) = x64();
    m.write_bytes_at(0x2000, &[b'h', 0, b'i', 0]).unwrap();
    let import = ImportName::ByName("WindowsCreateString".into());
    let outcome = SystemCalls::call(&ctx, &mut m, "combase.dll", &import, &Args::new(vec![0x2000, 2, 0x3000], true), 0).unwrap();
    assert_eq!(outcome.wide.unwrap_or(u64::from(outcome.value)), 0);
    assert_ne!(m.read_u64_at(0x3000).unwrap(), 0);
}

#[test]
fn a_point_by_value_is_one_argument_of_a_64_bit_drag_call() {
    // DAD_DragEnterEx(HWND, POINT) and DAD_DragMove(POINT): the POINT two
    // 32-bit slots, one 64-bit register.
    assert_eq!(esp_after("shell32.dll", "DAD_DragEnterEx", &[0x10, 5, 6]), popped(3));
    assert_eq!(esp_after("shell32.dll", "DAD_DragMove", &[5, 6]), popped(2));
    assert_eq!(count64("shell32.dll", "DAD_DragEnterEx"), Some(2));
    assert_eq!(count64("shell32.dll", "DAD_DragMove"), Some(1));
    let (ctx, mut m) = x64();
    let import = ImportName::ByName("DAD_DragEnterEx".into());
    let outcome = SystemCalls::call(&ctx, &mut m, "shell32.dll", &import, &Args::new(vec![0x10, 6 << 32 | 5], true), 0).unwrap();
    assert_eq!(outcome.value, 1);
}
