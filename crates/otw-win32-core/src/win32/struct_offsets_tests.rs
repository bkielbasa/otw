//! The structure layouts scripts/struct-offsets.py showed wrong against
//! the Win32 metadata (#2125): each field read and written where Windows
//! has it, in a 64-bit program's structure above 4 GiB and in a 32-bit
//! program's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, High};
use crate::win32::x64::{View, LVITEM};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// Above 4 GiB: a 64-bit program's heap there.
const HIGH: u64 = 0x8_0000_1000;

#[test]
fn a_64_bit_lvitems_column_formats_are_a_pointer_and_its_group_after_them() {
    // LVITEMW on x64: ..., cColumns at 60, puColumns at 64, piColFmt at
    // 72, iGroup at 80; 88 bytes.
    let mut m = High::new();
    m.write_u64_at(HIGH + 72, 0x9_0000_0040).unwrap();
    m.write_u32_at(HIGH + 80, 7).unwrap();
    let item = View::new_at(&m, &LVITEM, HIGH);
    assert_eq!(item.get(&mut m, 13), 0x9_0000_0040, "piColFmt whole");
    assert_eq!(item.get32(&mut m, 14), 7, "iGroup");
    assert_eq!((LVITEM.size(true), LVITEM.size(false)), (88, 60));
    item.set(&mut m, 14, 9);
    assert_eq!(m.read_u32_at(HIGH + 80).unwrap(), 9);
}

/// A program's SHFileOperationW of an SHFILEOPSTRUCTW at `at` that deletes
/// nothing (FO_DELETE of an empty list).
fn file_operation(ctx: &ApiContext, m: &mut dyn GuestMemory, at: u64) {
    let x64_program = m.ptr_size() == 8;
    let from = 0x3000u64;
    m.write_bytes_at(from, &[0; 4]).unwrap();
    if x64_program {
        m.write_u32_at(at + 8, 3).unwrap();
        m.write_u64_at(at + 16, from).unwrap();
    } else {
        m.write_u32_at(at + 4, 3).unwrap();
        m.write_u32_at(at + 8, from as u32).unwrap();
    }
    let import = ImportName::ByName("SHFileOperationW".into());
    let args = if x64_program { Args::new(vec![at], true) } else { Args::narrow(&[at as u32]) };
    SystemCalls::call(ctx, m, "shell32.dll", &import, &args, 0).expect("SHFileOperationW handled");
}

#[test]
fn a_32_bit_programs_file_operation_is_told_nothing_was_aborted_at_its_packed_offset() {
    // A 32-bit SHFILEOPSTRUCTW is packed to bytes: fFlags at 16 (2
    // bytes), fAnyOperationsAborted at 18, hNameMappings at 22.
    let at = 0x2000;
    let (ctx, mut m) = x86();
    m.write_u32_at(at + 18, 0xFFFF_FFFF).unwrap();
    m.write_u32_at(at + 22, 0xDEAD_BEEF).unwrap();
    file_operation(&ctx, &mut m, at);
    assert_eq!(m.read_u32_at(at + 18).unwrap(), 0, "fAnyOperationsAborted cleared");
    assert_eq!(m.read_u32_at(at + 22).unwrap(), 0xDEAD_BEEF, "hNameMappings kept");
    // A 64-bit one's above 4 GiB: fAnyOperationsAborted at 36,
    // hNameMappings at 40.
    let (ctx, _) = x64();
    let mut m = High::new();
    m.write_u32_at(HIGH + 36, 1).unwrap();
    m.write_u64_at(HIGH + 40, 0x9_0000_0000).unwrap();
    file_operation(&ctx, &mut m, HIGH);
    assert_eq!(m.read_u32_at(HIGH + 36).unwrap(), 0);
    assert_eq!(m.read_u64_at(HIGH + 40).unwrap(), 0x9_0000_0000);
}
