//! LoadLibrary with too little memory (#2853): ERROR_NOT_ENOUGH_MEMORY, not
//! that the DLL is not there or is no DLL, and nothing of it is kept.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::testing::{big, pe};
use crate::platform::sized::TestHeap;

/// A 64-bit process's memory: what is mapped, kept as it is given.
#[derive(Default)]
struct Space(std::collections::BTreeMap<u32, Vec<u8>>);

impl Space {
    fn at(&mut self, va: u32) -> Option<&mut [u8]> {
        let (&base, bytes) = self.0.range_mut(..=va).next_back()?;
        bytes.get_mut((va - base) as usize..)
    }
}

impl GuestMemory for Space {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some(self.at(va)?.get(..len)?.to_vec())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.at(va)?.get_mut(..bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        // (Its pages, as the kernel makes them: not the heap's.)
        self.0.insert(preferred, crate::kernel::sized::zeroed(size as usize)?);
        Some(preferred)
    }
    fn unmap(&mut self, va: u32, _size: u32) -> bool {
        self.0.remove(&va).is_some()
    }
}

#[test]
fn a_dll_there_is_no_memory_for_fails_with_that_and_leaves_nothing() {
    const LARGE: usize = 0x2_0000;
    let drive = crate::win32::crt::TestDir::drive("dll-memory");
    // One read whole, and one large enough to be kept once read.
    for (name, size) in [("SMALL.DLL", 0x8_0000), ("BIG.DLL", CACHE_FROM as usize + 0x1_0000)] {
        std::fs::write(drive.join(name), big(pe(true, true, &[], &["f"]), size)).unwrap();
        let path = format!("C:\\{name}");
        let mut refusals = 0;
        for given in 0.. {
            file_cache().retain(|path, _| path.file_name().is_none_or(|file| file != name));
            let ctx = ApiContext::default();
            let mut memory = Space::default();
            let (loaded, refused) = TestHeap::refusing(LARGE, given, || load_library(&ctx, &mut memory, &path, 0));
            if !refused {
                assert!(loaded.is_ok(), "{name}: {loaded:?}");
                break;
            }
            refusals += 1;
            // (A big file refused once is read once more, with what was
            // kept let go.)
            if loaded.is_ok() {
                continue;
            }
            assert_eq!(loaded, Err(NO_MEMORY), "{name}: without its large block {given}");
            assert!(memory.0.is_empty(), "{name}: its address space is given back");
            assert!(ctx.modules.borrow().is_empty());
        }
        assert!(refusals >= 3, "{name}: its file, its address space and its image: {refusals}");
    }
}
