//! GetProcAddress through a loaded DLL's forwarder.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::testing::pe;
use crate::kernel::pe::PeImage;

struct NoMemory;
impl GuestMemory for NoMemory {
    fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
        None
    }
    fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
        None
    }
    fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
        None
    }
}

/// FreeCAD's libcblas.dll forwards `cblas_sdot` to
/// `openblas.dll.cblas_sdot`: the DLL's name has its extension already.
#[test]
fn a_forwarder_that_names_the_dll_with_its_extension_is_followed() {
    for x64 in [false, true] {
        for forwarder in ["f=openblas.dll.f", "f=openblas.f"] {
            let ctx = ApiContext::default();
            for (file, export, base) in [("libcblas.dll", forwarder, 0x1000_0000), ("openblas.dll", "f", 0x1100_0000)] {
                let image = PeImage::parse(pe(x64, true, &[], &[export])).unwrap();
                ctx.modules.borrow_mut().push(LoadedModule::at(file.into(), &image, base));
            }
            let target = ctx.modules.borrow()[1].exports_by_name.get("f").copied();
            assert!(target.is_some());
            assert_eq!(proc_address(&ctx, &mut NoMemory, 0x1000_0000, &ImportName::ByName("f".into()), 0), target, "{x64} {forwarder}");
        }
    }
}
