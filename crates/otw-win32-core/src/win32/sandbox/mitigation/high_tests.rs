//! Set/GetProcessMitigationPolicy of a 64-bit program whose buffers are
//! above 4 GiB (Round 18 of #2028): the policy's flags were read and
//! written at the low halves. The same calls below 4 GiB and above it give
//! the same answers, and the run above writes nothing in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::{call, EXTENSION_POINT_DISABLE};
use crate::win32::nt6::testing::High;
use crate::win32::{kobj, ApiContext, GuestMemoryAt};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;

fn run(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn policy(base: u64) -> (Vec<u64>, High) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = kobj::with(|k| k.new_pid(0, false));
        shared.x64 = true;
    }
    let mut m = High::new();
    let class = EXTENSION_POINT_DISABLE as u64;
    m.write_u32_at(base, 1).unwrap(); // DisableExtensionPoints
    let set = run(&ctx, &mut m, "SetProcessMitigationPolicy", &[class, base, 4]);
    m.write_u32_at(base + 0x10, 0xEEEE_EEEE).unwrap();
    let got = run(&ctx, &mut m, "GetProcessMitigationPolicy", &[u64::MAX, class, base + 0x10, 4]);
    let flags = u64::from(m.read_u32_at(base + 0x10).unwrap());
    (vec![set, got, flags], m)
}

#[test]
fn a_policys_flags_are_read_and_written_whole() {
    let (low, _) = policy(LOW);
    let (high, m) = policy(HEAP);
    assert_eq!(high, low);
    assert_eq!(low, [1, 1, 1]);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
