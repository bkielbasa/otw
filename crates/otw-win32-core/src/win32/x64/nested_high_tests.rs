//! A call the subsystem makes itself in the middle of a 64-bit program's
//! (a W function's A call) and `whole_arg` (#2028, #2102). `whole_arg`
//! takes argument `i` for the program's argument `i` when the two lists
//! are as long and the low halves are the same; a nested call with the
//! program's count that gives 0 of its own where the program gave a
//! pointer whose low half is 0 (one at 0x8_0000_0000) got the program's
//! pointer. GetFullPathNameW's A call, which gives lpFilePart as 0 and
//! writes the W call's itself, wrote a pointer into OTW's buffer at the
//! program's lpFilePart (also when the W call writes none: a buffer too
//! small). The A call now carries its own whole arguments (`as_call`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// The mechanism: a nested list as long as the program's, with a 0 of its
/// own where the program's pointer has a low half of 0, gets the
/// program's pointer there; one with its own whole arguments gets them.
#[test]
fn a_nested_calls_zero_is_the_programs_pointer_unless_it_carries_its_own() {
    let ctx = ApiContext::default();
    let program = [HEAP + 0x100, 4, HEAP + 0x900, HEAP];
    let nested: [u32; 4] = [0x5000_0000, 0x400, 0x5000_1000, 0];
    super::as_call(&ctx, &program, || {
        assert_eq!(super::whole_arg(&ctx, &nested, 3), HEAP, "the program's pointer for the nested call's 0");
        assert_eq!(super::whole_arg(&ctx, &nested, 0), 0x5000_0000, "a value of its own differs: its own");
        let own: Vec<u64> = nested.iter().map(|&v| u64::from(v)).collect();
        super::as_call(&ctx, &own, || assert_eq!(super::whole_arg(&ctx, &nested, 3), 0));
    });
}

/// GetFullPathNameW with lpFilePart at 0x8_0000_0000 and a buffer too
/// small: the A call wrote its own lpFilePart (a pointer into OTW's
/// buffer) there; the W call writes none, so it stays as it was.
#[test]
fn get_full_path_name_ws_a_call_leaves_a_file_part_whose_low_half_is_0_alone() {
    let (ctx, mut m) = x64();
    let units: Vec<u16> = "C:\\dir\\file.txt".encode_utf16().collect();
    unicode::write_wide_at(&mut m, HEAP + 0x100, &units, true);
    m.write_u64_at(HEAP, 0x1234_5678_9ABC_DEF0).unwrap();
    // 16 characters with the NUL: 4 is too small.
    assert_eq!(call(&ctx, &mut m, "GetFullPathNameW", &[HEAP + 0x100, 4, HEAP + 0x900, HEAP]), 16);
    assert_eq!(m.read_u64_at(HEAP), Some(0x1234_5678_9ABC_DEF0), "*lpFilePart not written");
    // With room: the W call's, into the program's buffer.
    assert_eq!(call(&ctx, &mut m, "GetFullPathNameW", &[HEAP + 0x100, 260, HEAP + 0x900, HEAP]), 15);
    assert_eq!(m.read_u64_at(HEAP), Some(HEAP + 0x900 + 7 * 2));
}
