//! A 64-bit program's external UI handler gets its context whole (#2100):
//! MsiSetExternalUI's and MsiSetExternalUIRecord's pvContext is
//! pointer-sized (`LPVOID`), often a pointer to the program's own object
//! above 4 GiB; it was kept as 32 bits and handed to the handler cut. The
//! handler (INSTALLUI_HANDLER, a pointer) is called at its whole address,
//! and MsiSetExternalUI gives the previous one back whole (it gave the
//! thunk OTW calls a 64-bit program's code above 4 GiB through).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

/// The program's object: its low half is 0x10, so a cut context is a
/// small number.
const CONTEXT: u64 = 0x8_0000_0010;
/// The program's handler, in its image above 4 GiB.
const HANDLER: u64 = 0x7FF6_1000_2000;

/// The program's call: `wide` its arguments, `narrow` what the 32-bit
/// handlers get (a code address above 4 GiB as its thunk).
fn call(ctx: &ApiContext, memory: &mut High, name: &str, wide: &[u64], narrow: &[u32]) -> ApiOutcome {
    crate::win32::x64::as_call(ctx, wide, || dispatch(ctx, memory, name, narrow)).unwrap()
}

#[test]
fn the_handler_is_called_at_its_whole_address_with_its_whole_context_and_given_back_whole() {
    use super::super::testing::{package, PRODUCT};
    let drive = crate::win32::crt::TestDir::drive("msi-ui2100");
    std::fs::write(drive.join("ui.msi"), package(PRODUCT, "1.0.0", true)).unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut memory = High::new();
    // (The thunk OTW calls the program's code above 4 GiB through, in
    // the memory below 4 GiB.)
    let thunk = crate::win32::x64::code(&ctx, &mut memory.low, HANDLER);
    assert!(u64::from(thunk) != HANDLER);
    // (handler, INSTALLLOGMODE_ACTIONSTART, context)
    let set = call(&ctx, &mut memory, "MsiSetExternalUIW", &[HANDLER, 0x100, CONTEXT], &[thunk, 0x100, CONTEXT as u32]);
    assert_eq!(set.wide.unwrap_or(u64::from(set.value)), 0);
    assert_eq!(install_package(&ctx, &mut memory, "C:\\ui.msi", "", None), ERROR_SUCCESS);
    let calls = memory.take_calls();
    let handled: Vec<&Vec<u64>> = calls.iter().filter(|(function, _)| *function == HANDLER).map(|(_, args)| args).collect();
    assert!(!handled.is_empty(), "the handler was not called at its whole address: {calls:x?}");
    for args in &handled {
        assert_eq!(args[0], CONTEXT, "the context, whole");
        assert_eq!(args[1], u64::from(MESSAGE_ACTIONSTART));
    }
    // The previous handler: the program's whole address, not the thunk.
    let unset = call(&ctx, &mut memory, "MsiSetExternalUIW", &[0, 0, 0], &[0, 0, 0]);
    assert_eq!(unset.wide, Some(HANDLER));
    assert_eq!(remove_product(&ctx, &mut memory, PRODUCT, "", None), ERROR_SUCCESS);
}

#[test]
fn the_record_handler_gets_its_whole_context_too() {
    use super::super::testing::{package, PRODUCT};
    let drive = crate::win32::crt::TestDir::drive("msi-uirec2100");
    std::fs::write(drive.join("ui.msi"), package(PRODUCT, "1.0.0", true)).unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut memory = High::new();
    let handler = 0x40_1000u64;
    let set = call(&ctx, &mut memory, "MsiSetExternalUIRecord", &[handler, 0x100, CONTEXT, 0], &[handler as u32, 0x100, CONTEXT as u32, 0]);
    assert_eq!(set.value, ERROR_SUCCESS);
    assert_eq!(install_package(&ctx, &mut memory, "C:\\ui.msi", "", None), ERROR_SUCCESS);
    let calls = memory.take_calls();
    let handled: Vec<&Vec<u64>> = calls.iter().filter(|(function, _)| *function == handler).map(|(_, args)| args).collect();
    assert!(!handled.is_empty(), "the record handler was not called: {calls:x?}");
    assert!(handled.iter().all(|args| args[0] == CONTEXT), "the context, whole: {handled:x?}");
    assert_eq!(remove_product(&ctx, &mut memory, PRODUCT, "", None), ERROR_SUCCESS);
}
