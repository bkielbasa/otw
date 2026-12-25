//! NtCreateKeyedEvent and NtOpenKeyedEvent of a 64-bit program whose
//! handle's out is above 4 GiB (Round 18 of #2028): the handle was written
//! at the low half. The same calls below 4 GiB and above it give the same
//! answers, and the run above writes nothing in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemoryAt};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;

fn run(base: u64) -> (Vec<(u64, bool)>, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let mut answers = Vec::new();
    for (i, name) in ["NtCreateKeyedEvent", "NtOpenKeyedEvent"].into_iter().enumerate() {
        let out = base + 0x100 + 8 * i as u64;
        m.write_u64_at(out, u64::MAX).unwrap();
        let status = super::call(&ctx, &mut m, name, &[out, 0x1F_0003, 0, 0]).unwrap_or_else(|| panic!("{name} not handled"));
        let handle = m.read_u64_at(out).unwrap();
        answers.push((status.wide.unwrap_or(u64::from(status.value)), handle != u64::MAX && handle != 0));
    }
    (answers, m)
}

#[test]
fn a_keyed_events_handle_is_written_whole() {
    let (low, _) = run(LOW);
    let (high, m) = run(HEAP);
    assert_eq!(high, low);
    assert_eq!(low[0], (0, true), "STATUS_SUCCESS and a handle");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
