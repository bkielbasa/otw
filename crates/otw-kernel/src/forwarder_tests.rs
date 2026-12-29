//! Export forwarders at load time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::pe::testing::pe;

#[test]
fn a_forwarders_dll_gets_dll_added_only_when_it_has_none() {
    let by_name = |dll: &str, name: &str| Some((dll.to_owned(), ImportName::ByName(name.to_owned())));
    assert_eq!(forward_target("NTDLL.RtlAllocateHeap"), by_name("NTDLL.dll", "RtlAllocateHeap"));
    // FreeCAD's libcblas.dll (conda's openblas).
    assert_eq!(forward_target("openblas.dll.cblas_sdot"), by_name("openblas.dll", "cblas_sdot"));
    assert_eq!(forward_target("OPENBLAS.DLL.#7"), Some(("OPENBLAS.DLL".to_owned(), ImportName::Ordinal(7))));
    assert_eq!(forward_target("nodot"), None);
    assert_eq!(forward_target("dll."), None);
    assert_eq!(forward_target(".name"), None);
}

#[test]
fn an_import_follows_a_forwarder_to_a_dll_loaded_with_it() {
    for is64 in [false, true] {
        for forwarder in ["f=openblas.dll.f", "f=openblas.f"] {
            let image = |dll: bool, imports: &[(&str, &[&str])], exports: &[&str]| PeImage::parse(pe(is64, dll, imports, exports)).unwrap();
            let inputs = vec![
                ("program.exe".to_owned(), image(false, &[("libcblas.dll", &["f"])], &[])),
                ("libcblas.dll".to_owned(), image(true, &[], &[forwarder])),
                ("openblas.dll".to_owned(), image(true, &[], &["f"])),
            ];
            let mut inputs = inputs;
            // (Built at one base; none has relocations to move it.)
            inputs[2].1.image_base += 0x0100_0000;
            let loaded = load(inputs, &crate::syscall::GenuineFirst).unwrap();
            // Nothing is left to a thunk: the slot has openblas' function.
            assert!(loaded.iat.entries.is_empty(), "{is64} {forwarder}");
            let program = &loaded.modules[0];
            let slot = program.image.imports[0].first_thunk_rva as usize;
            let value = u32::from_le_bytes(program.memory[slot..slot + 4].try_into().unwrap());
            let target = &loaded.modules[2].image;
            assert_eq!(value, target.image_base + target.export_directory.as_ref().unwrap().rva_for_name("f").unwrap(), "{is64} {forwarder}");
        }
    }
}
