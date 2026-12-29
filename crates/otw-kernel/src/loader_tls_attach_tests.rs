//! What a DLL loaded with the program is called at for
//! DLL_PROCESS_ATTACH (#2003): its TLS callbacks, then its entry point.
//! GLib (GIMP 3) checks that its TLS callback ran.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::pe::PeImage;

/// A mapped module at `base` whose TLS directory (at RVA 0x200) lists
/// `callbacks` (VAs) at RVA 0x300, entry point `entry_rva`.
fn module(is64: bool, base: u32, callbacks: &[u64], entry_rva: u32, tls: bool) -> MappedModule {
    let mut memory = vec![0u8; 0x1000];
    memory[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    let width = if is64 { 8 } else { 4 };
    let directory = 0x80 + 24 + if is64 { 112 } else { 96 } + 9 * 8;
    if tls {
        memory[directory..directory + 4].copy_from_slice(&0x200u32.to_le_bytes());
        memory[directory + 4..directory + 8].copy_from_slice(&(6 * width as u32).to_le_bytes());
        // AddressOfCallBacks, the fourth field.
        let list = u64::from(base) + 0x300;
        memory[0x200 + 3 * width..0x200 + 4 * width].copy_from_slice(&list.to_le_bytes()[..width]);
        for (slot, callback) in callbacks.iter().enumerate() {
            memory[0x300 + slot * width..0x300 + (slot + 1) * width].copy_from_slice(&callback.to_le_bytes()[..width]);
        }
    }
    let image = PeImage {
        bytes: Vec::<u8>::new().into(),
        machine: if is64 { 0x8664 } else { 0x14C },
        image_base: base,
        entry_rva,
        size_of_image: 0x1000,
        size_of_headers: 0x200,
        sections: Vec::new(),
        imports: Vec::new(),
        export_directory: None,
        relocations: Some((0, 0)),
        is64,
        preferred_base: u64::from(base),
        parts: None,
    };
    MappedModule { name: "libglib-2.0-0.dll".into(), image, memory }
}

#[test]
fn a_dlls_tls_callbacks_come_before_its_entry_point() {
    for is64 in [false, true] {
        let base = 0x6000_0000u32;
        let b = u64::from(base);
        let calls = attach_calls(&module(is64, base, &[b + 0x510, b + 0x520], 0x400, true));
        assert_eq!(calls, [b + 0x510, b + 0x520, b + 0x400], "64-bit: {is64}");
        // No callbacks in the list: the entry point alone.
        assert_eq!(attach_calls(&module(is64, base, &[], 0x400, true)), [b + 0x400]);
        // No TLS directory.
        assert_eq!(attach_calls(&module(is64, base, &[], 0x400, false)), [b + 0x400]);
        // No entry point: the callbacks alone (they still run).
        assert_eq!(attach_calls(&module(is64, base, &[b + 0x510], 0, true)), [b + 0x510]);
        assert!(attach_calls(&module(is64, base, &[], 0, false)).is_empty());
    }
}

/// A DLL with thread-local data and no callbacks is one that
/// DisableThreadLibraryCalls does nothing for (#2620).
#[test]
fn a_dll_without_a_tls_directory_is_told_from_one_without_callbacks() {
    for is64 in [false, true] {
        let base = 0x6000_0000u32;
        assert_eq!(tls_callbacks(&module(is64, base, &[0x6000_0510], 0x400, true)), Some(vec![0x6000_0510]));
        assert_eq!(tls_callbacks(&module(is64, base, &[], 0x400, true)), Some(Vec::new()));
        assert_eq!(tls_callbacks(&module(is64, base, &[], 0x400, false)), None);
    }
}

#[test]
fn a_callback_list_outside_the_module_is_none() {
    // AddressOfCallBacks below the base or past the image: nothing read.
    let mut m = module(true, 0x6000_0000, &[], 0x400, true);
    m.memory[0x200 + 24..0x200 + 32].copy_from_slice(&0x1000u64.to_le_bytes());
    assert_eq!(attach_calls(&m), [0x6000_0400]);
    m.memory[0x200 + 24..0x200 + 32].copy_from_slice(&0x7000_0000u64.to_le_bytes());
    assert_eq!(attach_calls(&m), [0x6000_0400]);
}

#[test]
fn the_dlls_calls_follow_the_init_order() {
    // Two DLLs, the second importing the first: the first's callbacks and
    // entry point, then the second's, as the loops in the builds walk them.
    let mut program = module(false, 0x40_0000, &[], 0x100, false);
    program.name = "gimp.exe".into();
    let first = module(false, 0x6000_0000, &[0x6000_0510], 0x400, true);
    let mut second = module(false, 0x6100_0000, &[0x6100_0510, 0x6100_0520], 0x400, true);
    second.name = "libgobject-2.0-0.dll".into();
    second.image.imports.push(crate::pe::DllImport { dll: "libglib-2.0-0.dll".into(), names: Vec::new(), original_thunk_rva: 0, first_thunk_rva: 0 });
    let modules = [program, second, first];
    let calls: Vec<u64> = init_order(&modules).into_iter().flat_map(|index| attach_calls(&modules[index])).collect();
    assert_eq!(calls, [0x6000_0510, 0x6000_0400, 0x6100_0510, 0x6100_0520, 0x6100_0400]);
    // The same, as the kernel takes them before it lets the images go.
    let attach = |name: &str, base, calls: &[u64]| Attach { name: name.into(), base, calls: calls.to_vec(), dll_main: true };
    let first = attach("libglib-2.0-0.dll", 0x6000_0000, &calls[..2]);
    let second = attach("libgobject-2.0-0.dll", 0x6100_0000, &calls[2..]);
    assert_eq!(attaches(&modules), [first, second]);
}
