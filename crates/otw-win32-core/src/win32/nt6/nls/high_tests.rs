//! A 64-bit program's strings and outs above 4 GiB reach the NLS,
//! thread-description and machine calls whole (#1963): Chromium names its
//! threads with SetThreadDescription and asks IsWow64Process2 with its
//! names and outs on stacks or heaps above 4 GiB; Qt 6 and .NET resolve
//! locale names and normalise and find strings there. Cut, a pointer
//! whose low half is 0 read as NULL and the answers went to the low half.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const CURRENT_THREAD: u64 = 0xFFFF_FFFF_FFFF_FFFE;
const CURRENT_PROCESS: u64 = 0xFFFF_FFFF_FFFF_FFFF;

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn setup() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let _ = m.write_bytes_at(HEAP, &[0xAA; 0x1000]);
    (ctx, m)
}

fn wide(m: &mut High, at: u64, text: &str) {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    m.write_bytes_at(at, &bytes).unwrap();
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

fn written_low(m: &High) -> Vec<u32> {
    (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect()
}

#[test]
fn thread_descriptions_and_machine_outs_above_4_gib_are_used_whole() {
    let (ctx, mut m) = setup();
    wide(&mut m, HEAP, "otw-1963 worker");
    assert_eq!(call(&ctx, &mut m, "SetThreadDescription", &[CURRENT_THREAD, HEAP]), 0);
    let thread = m.current_thread();
    assert!(crate::win32::sync::thread_label(thread).contains("otw-1963 worker"), "{}", crate::win32::sync::thread_label(thread));
    // GetThreadDescription(thread, &description): NULL (E_NOTIMPL).
    call(&ctx, &mut m, "GetThreadDescription", &[CURRENT_THREAD, HEAP + 0x100]);
    assert_eq!((m.read_u64_at(HEAP + 0x100), m.read_bytes_at(HEAP + 0x108, 1).unwrap()), (Some(0), vec![0xAA]));
    // IsWow64Process2(process, &process machine, &native machine).
    assert_eq!(call(&ctx, &mut m, "IsWow64Process2", &[CURRENT_PROCESS, HEAP + 0x200, HEAP + 0x208]), 1);
    let native = ctx.shared.borrow().native_machine();
    assert_eq!(m.read_u16_at(HEAP + 0x200), Some(0), "not under WOW64");
    assert_eq!(m.read_u16_at(HEAP + 0x208), Some(native));
    // GetMachineTypeAttributes(machine, &attributes).
    assert_eq!(call(&ctx, &mut m, "GetMachineTypeAttributes", &[0x8664, HEAP + 0x300]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x300), Some(super::machine_type_attributes(native, 0x8664)));
    // IsWow64GuestMachineSupported(machine, &supported).
    assert_eq!(call(&ctx, &mut m, "IsWow64GuestMachineSupported", &[0x14C, HEAP + 0x310]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x310), Some(1));
    // GetSystemWow64Directory2W(buffer, size, machine).
    let folder = crate::win32::crt::SYSWOW64;
    assert_eq!(call(&ctx, &mut m, "GetSystemWow64Directory2W", &[HEAP + 0x400, 260, 0x14C]), folder.len() as u64);
    assert_eq!(text(&mut m, HEAP + 0x400), folder);
    assert!(written_low(&m).is_empty(), "written at the low halves: {:x?}", written_low(&m));
}

#[test]
fn locale_names_and_strings_above_4_gib_are_read_and_written_whole() {
    let (ctx, mut m) = setup();
    wide(&mut m, HEAP, "de-DE");
    // IsValidLocaleName(name): its low half, NULL, is not a locale.
    assert_eq!(call(&ctx, &mut m, "IsValidLocaleName", &[HEAP]), 1);
    // ResolveLocaleName(name, buffer, length).
    assert_eq!(call(&ctx, &mut m, "ResolveLocaleName", &[HEAP, HEAP + 0x100, 85]), 6);
    assert_eq!(text(&mut m, HEAP + 0x100), "de-DE");
    // FindNLSStringEx(locale, flags, source, length, value, length,
    // &found length, version, reserved, sort handle).
    wide(&mut m, HEAP + 0x200, "hello world");
    wide(&mut m, HEAP + 0x240, "world");
    let found = call(&ctx, &mut m, "FindNLSStringEx", &[HEAP, 0, HEAP + 0x200, u64::MAX, HEAP + 0x240, u64::MAX, HEAP + 0x280, 0, 0, 0]);
    assert_eq!((found, m.read_u32_at(HEAP + 0x280)), (6, Some(5)));
    // NormalizeString(form, source, length, destination, length).
    assert_eq!(call(&ctx, &mut m, "NormalizeString", &[1, HEAP + 0x200, u64::MAX, HEAP + 0x300, 64]), 12);
    assert_eq!(text(&mut m, HEAP + 0x300), "hello world");
    // GetNLSVersionEx(function, locale, NLSVERSIONINFOEX): its size kept,
    // the rest 0.
    m.write_u32_at(HEAP + 0x400, 32).unwrap();
    assert_eq!(call(&ctx, &mut m, "GetNLSVersionEx", &[1, HEAP, HEAP + 0x400]), 1);
    assert_eq!(m.read_bytes_at(HEAP + 0x400, 33).unwrap(), [&[32u8, 0, 0, 0][..], &[0; 28], &[0xAA]].concat());
    // GetCalendarInfoEx(locale, calendar, reserved, CAL_SCALNAME, buffer, length, &number).
    assert_eq!(call(&ctx, &mut m, "GetCalendarInfoEx", &[HEAP, 1, 0, 2, HEAP + 0x500, 64, 0]), 19);
    assert_eq!(text(&mut m, HEAP + 0x500), "Gregorian Calendar");
    assert!(written_low(&m).is_empty(), "written at the low halves: {:x?}", written_low(&m));
}
