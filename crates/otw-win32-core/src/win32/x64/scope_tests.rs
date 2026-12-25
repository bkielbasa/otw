//! Each call's own whole arguments (#2066): a call OTW makes itself in the
//! middle of a 64-bit program's gets none of the program's unless it
//! passes on the program's very list or carries its own (`as_call`), and
//! the program's come back when it returns.
//!
//! Two coincidences, for each way OTW calls a handler: a 0 of OTW's own
//! where the program gave a pointer whose low half is 0 (one at
//! 0x8_0000_0000), and a value of OTW's own that is the low half of the
//! program's pointer at that place (0x100 where it gave 0x8_0000_0100).
//! IsBadReadPtr answers which the first argument was (1 for NULL), and
//! InterlockedIncrement where it added (at the whole address).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::scope;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

/// OTW's own call (`dispatch_with_memory`).
fn own(ctx: &ApiContext, m: &mut High, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// A call OTW passes on (`dispatch_forwarded`).
fn forwarded(ctx: &ApiContext, m: &mut High, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_forwarded(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// The program's (or a guest callback's) own call, from 64-bit code.
fn program(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// The two counters: 41 below 4 GiB, 7 at the program's pointer above.
fn counters(m: &mut High) {
    m.write_u32(0x100, 41).unwrap();
    m.write_u32_at(HEAP + 0x100, 7).unwrap();
}

/// `f` inside the program's call with these whole and narrow arguments.
fn in_program_call<R>(ctx: &ApiContext, whole: &[u64], narrow: &[u32], f: impl FnOnce() -> R) -> R {
    let _scope = scope::program_call(ctx);
    scope::program_args(ctx, whole.to_vec(), narrow);
    f()
}

/// `whole_arg` itself: the program's call sees its own; a list of OTW's
/// with the same count and a 0, or a low half, of its own at the
/// program's pointer's place sees its own; the program's very list
/// passed on sees the program's; after each the program's again.
#[test]
fn an_own_call_sees_its_own_and_the_programs_very_list_the_programs() {
    let ctx = ApiContext::default();
    let narrow = [0x100u32, 4, 0x900, 0];
    in_program_call(&ctx, &[HEAP + 0x100, 4, HEAP + 0x900, HEAP], &narrow, || {
        assert_eq!(super::whole_arg(&ctx, &narrow, 3), HEAP);
        let nested = [0x5000_0000u32, 0x400, 0x5000_1000, 0];
        super::own_call(&ctx, &nested, || assert_eq!(super::whole_arg(&ctx, &nested, 3), 0, "its own 0"));
        let copy = narrow;
        super::own_call(&ctx, &copy, || {
            assert_eq!(super::whole_arg(&ctx, &copy, 0), 0x100, "its own 0x100");
            assert_eq!(super::whole_arg(&ctx, &copy, 3), 0);
        });
        super::own_call(&ctx, &narrow, || assert_eq!(super::whole_arg(&ctx, &narrow, 0), HEAP + 0x100, "passed on"));
        // A part of the very list (`&args[..2]`, `&args[2..]`): its part.
        let (head, tail) = (&narrow[..2], &narrow[2..]);
        super::own_call(&ctx, head, || assert_eq!(super::whole_args(&ctx, head), [HEAP + 0x100, 4]));
        super::own_call(&ctx, tail, || assert_eq!(super::whole_args(&ctx, tail), [HEAP + 0x900, HEAP]));
        assert_eq!(super::whole_arg(&ctx, &narrow, 0), HEAP + 0x100, "the program's again");
        assert_eq!(super::whole_arg(&ctx, &narrow, 3), HEAP);
    });
    assert_eq!(super::whole_arg(&ctx, &narrow, 3), 0, "none after the program's call");
}

/// `dispatch_with_memory` in the middle of the program's call.
#[test]
fn dispatch_with_memory_gives_its_own_zero_and_its_own_low_value() {
    let (ctx, mut m) = x64();
    let narrow = [0u32, 4];
    let null = in_program_call(&ctx, &[HEAP, 4], &narrow, || own(&ctx, &mut m, "IsBadReadPtr", &[0, 4]));
    assert_eq!(null, 1, "its own NULL, not the program's pointer at 0x8_0000_0000");
    counters(&mut m);
    let narrow = [0x100u32];
    let new = in_program_call(&ctx, &[HEAP + 0x100], &narrow, || own(&ctx, &mut m, "InterlockedIncrement", &[0x100]));
    assert_eq!(new, 42);
    assert_eq!((m.read_u32(0x100), m.read_u32_at(HEAP + 0x100)), (Some(42), Some(7)), "its own counter, not the program's");
}

/// `dispatch_forwarded` the same way; with the program's very list it
/// passes the program's on.
#[test]
fn dispatch_forwarded_gives_its_own_unless_it_passes_the_programs_list_on() {
    let (ctx, mut m) = x64();
    let narrow = [0u32, 4];
    let (null, passed) = in_program_call(&ctx, &[HEAP, 4], &narrow, || {
        (forwarded(&ctx, &mut m, "IsBadReadPtr", &[0, 4]), forwarded(&ctx, &mut m, "IsBadReadPtr", &narrow))
    });
    assert_eq!((null, passed), (1, 0), "its own NULL; the program's pointer passed on");
    counters(&mut m);
    let narrow = [0x100u32];
    in_program_call(&ctx, &[HEAP + 0x100], &narrow, || {
        assert_eq!(forwarded(&ctx, &mut m, "InterlockedIncrement", &[0x100]), 42);
        assert_eq!(forwarded(&ctx, &mut m, "InterlockedIncrement", &narrow), 8, "the program's, passed on");
    });
    assert_eq!((m.read_u32(0x100), m.read_u32_at(HEAP + 0x100)), (Some(42), Some(8)));
}

/// A call made with whole arguments of its own (`as_call`: a W
/// function's A call, an Ex function's plain one, a forwarder's): those,
/// in either coincidence; a call nested in that one has none of them.
#[test]
fn an_offered_call_gets_what_it_carries_and_its_own_calls_none() {
    let (ctx, mut m) = x64();
    let narrow = [0u32, 4];
    in_program_call(&ctx, &[HEAP, 4], &narrow, || {
        assert_eq!(super::as_call(&ctx, &[0, 4], || own(&ctx, &mut m, "IsBadReadPtr", &[0, 4])), 1);
        assert_eq!(super::as_call(&ctx, &[HEAP, 4], || own(&ctx, &mut m, "IsBadReadPtr", &[0, 4])), 0, "carried whole");
        let offered = [0u32, 4];
        super::as_call(&ctx, &[HEAP, 4], || {
            super::own_call(&ctx, &offered, || {
                assert_eq!(super::whole_arg(&ctx, &offered, 0), HEAP, "taken by the call");
                let deeper = [0u32, 4];
                super::own_call(&ctx, &deeper, || assert_eq!(super::whole_arg(&ctx, &deeper, 0), 0, "none in a call nested in it"));
                assert_eq!(super::whole_arg(&ctx, &offered, 0), HEAP, "its own again");
            })
        });
    });
    counters(&mut m);
    let narrow = [0x100u32];
    let new = in_program_call(&ctx, &[HEAP + 0x100], &narrow, || super::as_call(&ctx, &[0x100], || own(&ctx, &mut m, "InterlockedIncrement", &[0x100])));
    assert_eq!((new, m.read_u32_at(HEAP + 0x100)), (42, Some(7)));
}

/// A handler OTW calls directly inside `as_call` (a COM method's API
/// call, a W function's twin by its handler): the offered arguments, and
/// the calls it makes after reading them none.
#[test]
fn a_handler_called_directly_takes_the_offer_and_its_calls_have_none() {
    let (ctx, mut m) = x64();
    let narrow = [0u32, 4];
    in_program_call(&ctx, &[HEAP, 4], &narrow, || {
        let direct = |m: &mut High, args: &[u32]| crate::win32::kernel32::dispatch(&ctx, m, "IsBadReadPtr", args).unwrap().value;
        assert_eq!(super::as_call(&ctx, &[0, 4], || direct(&mut m, &[0, 4])), 1, "its own NULL");
        assert_eq!(super::as_call(&ctx, &[HEAP, 4], || direct(&mut m, &[0, 4])), 0, "carried whole");
        let handlers = [0u32, 4];
        super::as_call(&ctx, &[HEAP, 4], || {
            assert_eq!(super::whole_arg(&ctx, &handlers, 0), HEAP);
            assert_eq!(own(&ctx, &mut m, "IsBadReadPtr", &[0, 4]), 1, "the handler's own call: none");
        });
    });
}

/// The program's arguments come back when a nested call returns early
/// (`?`) or unwinds, and an offer when its call is over.
#[test]
fn the_programs_arguments_come_back_after_an_early_return_and_a_panic() {
    let ctx = ApiContext::default();
    let narrow = [0u32, 4];
    in_program_call(&ctx, &[HEAP, 4], &narrow, || {
        let nested = [0u32, 4];
        let early: Option<u32> = super::own_call(&ctx, &nested, || {
            let none: Option<u32> = None;
            none?;
            Some(1)
        });
        assert_eq!(early, None);
        assert_eq!(super::whole_arg(&ctx, &narrow, 0), HEAP);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            super::as_call(&ctx, &[1, 2], || super::own_call(&ctx, &nested, || panic!("the handler fails")))
        }));
        assert!(caught.is_err());
        assert_eq!(super::whole_arg(&ctx, &narrow, 0), HEAP, "the program's after unwinding");
        let offered = super::as_call(&ctx, &[HEAP + 8, 4], || super::whole_arg(&ctx, &[8, 4], 0));
        assert_eq!(offered, HEAP + 8);
        assert_eq!(super::whole_arg(&ctx, &[8, 4], 0), 8, "the offer gone with its call");
    });
}

/// A guest callback inside OTW's nested call (a window procedure, an
/// enumeration's callback): its own API calls see their own arguments,
/// not the nested call's nor the program's, also those answered before
/// the subsystem (GetTempPath2W, by ntdll's layer), and the nested call's
/// come back after.
#[test]
fn a_guest_callbacks_calls_inside_a_nested_call_see_their_own() {
    let (ctx, mut m) = x64();
    let narrow = [0u32, 4];
    in_program_call(&ctx, &[HEAP, 4], &narrow, || {
        let offered = [0u32, 4];
        super::as_call(&ctx, &[HEAP, 4], || {
            super::own_call(&ctx, &offered, || {
                assert_eq!(program(&ctx, &mut m, "IsBadReadPtr", &[0, 4]), 1, "the callback's NULL");
                assert_eq!(super::whole_arg(&ctx, &offered, 0), HEAP, "the nested call's after the callback");
            })
        });
    });
    // The program's call had a buffer at 0x8_0000_0900; the callback's
    // is at 0x900.
    m.write_bytes_at(HEAP + 0x900, &[0xAA; 8]).unwrap();
    let narrow = [260u32, 0x900];
    in_program_call(&ctx, &[260, HEAP + 0x900], &narrow, || {
        let nested = [0u32, 4];
        super::own_call(&ctx, &nested, || {
            assert!(program(&ctx, &mut m, "GetTempPath2W", &[260, 0x900]) > 0);
        });
        assert_eq!(super::whole_arg(&ctx, &narrow, 1), HEAP + 0x900, "the program's after");
    });
    assert_eq!(m.read_bytes_at(HEAP + 0x900, 8), Some(vec![0xAA; 8]), "not at the program's buffer");
    assert_ne!(m.read_bytes(0x900, 2), Some(vec![0, 0]), "at the callback's own");
}

/// GetTempPath2W gives its plain twin the program's buffer whole: above
/// 4 GiB it was cut to its low half.
#[test]
fn get_temp_path2_w_writes_a_buffer_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let length = program(&ctx, &mut m, "GetTempPath2W", &[260, HEAP + 0x900]);
    assert!(length > 0);
    let units = unicode::read_wstr_at(&mut m, HEAP + 0x900);
    assert_eq!(units.len() as u64, length);
    assert_eq!(m.read_bytes(0x900, 2), Some(vec![0, 0]), "nothing at the low half");
}

/// A W function wrapped around its A function (GetVolumeInformationW):
/// the A call carries the program's pointers it passes on whole (the
/// serial number's, above 4 GiB) and its own copies.
#[test]
fn a_wrapped_w_functions_a_call_carries_the_programs_pointers_it_passes_on() {
    let (ctx, mut m) = x64();
    let root: Vec<u16> = "C:\\".encode_utf16().collect();
    unicode::write_wide_at(&mut m, HEAP + 0x100, &root, true);
    let args = [HEAP + 0x100, HEAP + 0x200, 32, HEAP + 0x300, HEAP + 0x308, HEAP + 0x310, HEAP + 0x400, 32];
    assert_eq!(program(&ctx, &mut m, "GetVolumeInformationW", &args), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x300), Some(0x1234_5678), "the serial number at the program's pointer");
    assert_eq!(m.read_u32_at(HEAP + 0x308), Some(255));
    assert_ne!(unicode::read_wstr_at(&mut m, HEAP + 0x400), Vec::<u16>::new(), "the file system's name");
}
