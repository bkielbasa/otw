//! The library's reads of environment variables on a host (the `std`
//! feature): the standard library's, counted per thread (#397).
//!
//! Reading a variable is not free, and costs differ by host: on Windows
//! `std::env::var_os` copies the name into a wide string on the heap
//! before it asks, even for a variable that is not set (Linux and macOS
//! use a buffer on the stack). A read made on every API call (a trace
//! switch such as `OTW_TRACE_X64`) was 4 heap allocations a call on the
//! Windows host only, and the bare-metal kernel looks the name up in its
//! configuration each time. So the calls made millions of times read the
//! switches once and keep them, and [`reads`] lets a test pin that the
//! dispatch of a call reads none, on every host.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};

thread_local! {
    /// Variables this thread has read through the library.
    static READS: Cell<u64> = const { Cell::new(0) };
}

/// How many environment variables the calling thread has read so far.
pub fn reads() -> u64 {
    READS.with(Cell::get)
}

fn counted() {
    let _ = READS.try_with(|n| n.set(n.get() + 1));
}

/// `std::env::var_os`, counted.
pub fn var_os<K: AsRef<OsStr>>(key: K) -> Option<OsString> {
    counted();
    ::std::env::var_os(key)
}

/// `std::env::var`, counted.
pub fn var<K: AsRef<OsStr>>(key: K) -> Result<String, ::std::env::VarError> {
    counted();
    ::std::env::var(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_are_counted_on_the_thread_that_makes_them() {
        let before = reads();
        let _ = var_os("OTW_HOST_ENV_TEST_UNSET");
        let _ = var("OTW_HOST_ENV_TEST_UNSET");
        assert_eq!(reads() - before, 2);
        std::thread::spawn(|| {
            let _ = var_os("OTW_HOST_ENV_TEST_UNSET");
        })
        .join()
        .unwrap();
        assert_eq!(reads() - before, 2, "another thread's read");
        // The library's own modules name `platform` as `std`.
        assert_eq!(crate::platform::env::var_os("OTW_HOST_ENV_TEST_UNSET"), None);
        assert_eq!(reads() - before, 3);
    }
}
