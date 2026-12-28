//! IFileDialog::Show with an owner window that is gone (#2472).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::user;

/// Guest memory of a 32- or 64-bit process.
struct Guest(std::collections::BTreeMap<u32, u8>, u32);

impl GuestMemory for Guest {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.0.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.1
    }
}

const OUT: u32 = 0x0010_0100;

/// As Windows' (fdplace2464.c, owner destroyed): Show answers
/// E_INVALIDARG and shows nothing, Open and Save As. (Without an owner
/// this test has no one to choose a file: cancelled.)
#[test]
fn show_fails_for_an_owner_that_is_gone() {
    for ptr in [4, 8] {
        for save in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            let mut memory = Guest(Default::default(), ptr);
            let iid = if save { &IID_IFILE_SAVE_DIALOG } else { &IID_IFILE_OPEN_DIALOG };
            assert_eq!(create(&ctx, &mut memory, save, iid, OUT), S_OK);
            let dialog = memory.read_u32(OUT).unwrap();
            let mut show = |owner: u32| dispatch(&ctx, &mut memory, "FileDialog_Show", &[dialog, owner]).unwrap().value;
            let gone = 0x0009_0042;
            assert!(user::names_no_window(&ctx, gone));
            assert_eq!(show(gone), E_INVALIDARG, "ptr {ptr} save {save}");
            assert_eq!(show(0), CANCELLED, "ptr {ptr} save {save}");
        }
    }
}
