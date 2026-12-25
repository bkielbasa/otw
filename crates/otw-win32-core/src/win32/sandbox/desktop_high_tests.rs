//! The window station and desktop calls take a 64-bit program's pointers
//! whole (#2028): names, information buffers, security descriptors, the
//! SECURITY_INFORMATION and the needed lengths above 4 GiB (the 64-bit
//! MSYS2 runtime's heap at 0x8_0000_0000, whose low half is 0) are read
//! and written there, and a name at an address whose low half is 0 is no
//! NULL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{kobj, nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.x64 = true;
    }
    (ctx, High::new())
}

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = super::super::call(ctx, m, "USER32.dll", name, args).unwrap_or_else(|| panic!("{name} not answered"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn stations_and_desktops_are_made_and_opened_by_names_above_4_gib() {
    let (ctx, mut m) = x64();
    // The names at the heap's start: its low half 0 is no NULL (an
    // unnamed station; a desktop must have a name).
    let station_a = put(&mut m, HEAP, b"OtwStation2028a\0");
    let station = user32(&ctx, &mut m, "CreateWindowStationA", &[station_a, 0, 0x37F, 0]);
    assert_ne!(station, 0);
    assert_ne!(user32(&ctx, &mut m, "OpenWindowStationA", &[station_a, 0, 0x37F]), 0, "found by its name");
    let station_w = put(&mut m, HEAP + 0x1_0000_0000, &wide("OtwStation2028w"));
    assert_ne!(user32(&ctx, &mut m, "CreateWindowStationW", &[station_w, 0, 0x37F, 0]), 0);
    assert_ne!(user32(&ctx, &mut m, "OpenWindowStationW", &[station_w, 0, 0x37F]), 0);
    let desktop_w = put(&mut m, HEAP + 0x2_0000_0000, &wide("OtwDesk2028w"));
    let desktop = user32(&ctx, &mut m, "CreateDesktopW", &[desktop_w, 0, 0, 0, 0x1FF, 0]);
    assert_ne!(desktop, 0, "the name read where it is");
    assert_ne!(user32(&ctx, &mut m, "OpenDesktopW", &[desktop_w, 0, 0, 0x1FF]), 0);
    let desktop_a = put(&mut m, HEAP + 0x3_0000_0000, b"OtwDesk2028a\0");
    assert_ne!(user32(&ctx, &mut m, "CreateDesktopA", &[desktop_a, 0, 0, 0, 0x1FF, 0]), 0);
    assert_ne!(user32(&ctx, &mut m, "OpenDesktopA", &[desktop_a, 0, 0, 0x1FF]), 0);
    // The Ex forms (+ heap size, reserved).
    let ex_w = put(&mut m, HEAP + 0x4_0000_0000, &wide("OtwDesk2028xw"));
    assert_ne!(user32(&ctx, &mut m, "CreateDesktopExW", &[ex_w, 0, 0, 0, 0x1FF, 0, 1024, 0]), 0);
    let ex_a = put(&mut m, HEAP + 0x5_0000_0000, b"OtwDesk2028xa\0");
    assert_ne!(user32(&ctx, &mut m, "CreateDesktopExA", &[ex_a, 0, 0, 0, 0x1FF, 0, 1024, 0]), 0);
    // GetUserObjectInformation (object, UOI_NAME, buffer, length,
    // &needed): the name and the length above 4 GiB.
    let needed = HEAP + 0x6_0000_0000;
    assert_eq!(user32(&ctx, &mut m, "GetUserObjectInformationW", &[desktop, 2, HEAP + 0x100, 64, needed]), 1);
    assert_eq!(crate::win32::unicode::read_wstr_at(&mut m, HEAP + 0x100), "OtwDesk2028w".encode_utf16().collect::<Vec<_>>());
    assert_eq!(m.read_u32_at(needed), Some(26));
    assert_eq!(user32(&ctx, &mut m, "GetUserObjectInformationA", &[station, 2, HEAP + 0x200, 64, needed]), 1);
    assert_eq!(crate::win32::read_cstr_at(&mut m, HEAP + 0x200), b"OtwStation2028a");
    assert_eq!(m.read_u32_at(needed), Some(16));
    low_half_untouched(&m);
}

#[test]
fn security_descriptors_are_given_above_4_gib() {
    let (ctx, mut m) = x64();
    let desktop_w = put(&mut m, HEAP + 0x40, &wide("OtwDeskSecurity2028"));
    let desktop = user32(&ctx, &mut m, "CreateDesktopW", &[desktop_w, 0, 0, 0, 0x1FF, 0]);
    // GetUserObjectSecurity (object, &information, descriptor, length,
    // &needed): DACL_SECURITY_INFORMATION read at the heap's start.
    put(&mut m, HEAP, &4u32.to_le_bytes());
    let (buffer, needed) = (HEAP + 0x1_0000_0000, HEAP + 0x2_0000_0000);
    assert_eq!(user32(&ctx, &mut m, "GetUserObjectSecurity", &[desktop, HEAP, buffer, 512, needed]), 1);
    let length = m.read_u32_at(needed).unwrap();
    assert!(length >= 20, "{length}");
    // A SECURITY_DESCRIPTOR_RELATIVE: revision 1, SE_DACL_PRESENT.
    assert_eq!(m.read_bytes_at(buffer, 1).unwrap(), [1]);
    assert_ne!(m.read_u16_at(buffer + 2).unwrap() & 0x4, 0, "a DACL");
    // GetKernelObjectSecurity (handle, information, ...).
    m.write_bytes_at(buffer, &[0; 64]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetKernelObjectSecurity", &[desktop, 4, buffer, 512, needed]), 1);
    assert_eq!(m.read_u32_at(needed), Some(length));
    assert_eq!(m.read_bytes_at(buffer, 1).unwrap(), [1]);
    low_half_untouched(&m);
}
