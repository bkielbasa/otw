//! COMDLG32's small calls of a 64-bit program whose buffers are above
//! 4 GiB (#2143): GetFileTitleA reads the path and writes the title at
//! their whole addresses, nothing in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// GetFileTitleA(path, buffer, size): "b.txt" of C:\a\b.txt, its length
/// the answer, both strings at addresses whose low halves are under
/// 64 KiB.
#[test]
fn get_file_title_reads_and_writes_above_4_gib() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let (path, title) = (0x8_0000_0100u64, 0x8_0000_0200u64);
    m.write_bytes_at(path, b"C:\\a\\b.txt\0").unwrap();
    let outcome = SystemCalls::call(&ctx, &mut m, "COMDLG32.dll", &ImportName::ByName("GetFileTitleA".into()), &Args::new(vec![path, title, 32], true), 0);
    assert_eq!(outcome.map(|o| o.value), Some(5));
    assert_eq!(crate::win32::read_cstr_at(&mut m, title), b"b.txt");
    low_half_untouched(&m);
}
