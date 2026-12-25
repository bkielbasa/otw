//! ShellExecuteA of a 64-bit program whose verb, file, parameters and
//! folder are above 4 GiB (Round 18 of #2028): they were read at the low
//! halves (no file at all). Read whole, a file that is not there is the
//! same answer as for the same texts below 4 GiB, and nothing is written
//! in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::pe::ImportName;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;

fn shell_execute(base: u64) -> (u32, u32, High) {
    let _drive = crate::win32::crt::TestDir::drive(&format!("shexec2028-{base:x}"));
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let texts: [&[u8]; 4] = [b"open\0", b"C:\\NoSuch2028\\app.exe\0", b"-v\0", b"C:\\NoSuch2028\0"];
    let mut whole = vec![0u64];
    for (i, text) in texts.iter().enumerate() {
        let at = base + 0x100 * (i as u64 + 1);
        m.write_bytes_at(at, text).unwrap();
        whole.push(at);
    }
    whole.push(1); // SW_SHOWNORMAL
    let narrow: Vec<u32> = whole.iter().map(|&v| v as u32).collect();
    let import = ImportName::ByName("ShellExecuteA".into());
    let outcome = crate::win32::x64::as_call(&ctx, &whole, || super::dispatch(&ctx, &mut m, &import, &narrow)).expect("handled");
    let error = ctx.shared.borrow().last_error;
    (outcome.value, error, m)
}

#[test]
fn shell_execute_reads_its_texts_whole() {
    let (low, low_error, _) = shell_execute(LOW);
    let (high, high_error, m) = shell_execute(HEAP);
    assert_eq!((high, high_error), (low, low_error));
    assert!(low <= 32, "a file that is not there is an error: {low}");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
