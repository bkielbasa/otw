//! Functions OTW lacks that a real program called (#88).
//!
//! The bare-metal kernel runs every program with `OTW_STUB_MISSING`: a
//! function OTW lacks returns a failure and the program goes on
//! (`otw_vm::win32::stubs`). Tests of real programs run the same way with
//! [`Watch`], and fail when a program needed a function that is not in the
//! reviewed list `tests/stubs-allowed.txt`: add it to OTW, or, once it is
//! clear the program copes with the failure, to the list with why.
//!
//! Include it with `#[path = "common/stubs.rs"] mod stubs;`.

#![allow(dead_code)]

/// The reviewed list.
pub const ALLOWED: &str = include_str!("../stubs-allowed.txt");

/// Stubs functions OTW lacks while it lives; as it goes, fails the test
/// if a program of it needed one the list does not name.
pub struct Watch;

impl Watch {
    pub fn start() -> Self {
        std::env::set_var("OTW_STUB_MISSING", "1");
        Watch
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let recorded = otw_vm::win32::stubs::recorded();
        check(recorded.iter().map(|(_, _, function, _)| function.as_str()));
    }
}

/// Fail when `functions` (`dll!Function`) has one the list does not name.
pub fn check<'a>(functions: impl IntoIterator<Item = &'a str>) {
    let new = otw_vm::win32::stubs::unexpected(functions, ALLOWED);
    assert!(
        new.is_empty(),
        "a program called functions OTW lacks that are not in tests/stubs-allowed.txt (implement them, or review and list them): {new:#?}"
    );
}
