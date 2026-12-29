//! What OTW needs from the system it runs on (the crate `otw-platform`).
//!
//! Every module of OTW names this crate `std` (`use crate::platform as
//! std;` in `otw-vm`, `otw-shader`, ...; `use crate as std;` here), so the
//! code reads as ordinary Rust. With the `std` feature it *is* the
//! standard library. Without it, it is the part of the standard library's
//! interface OTW uses, built on `core` and `alloc` and on what the
//! bare-metal kernel provides through the `System` trait (files, clock,
//! log).
//!
//! Without `std` it also exports the printing and thread-local macros
//! (`eprintln!`, `println!`, `eprint!`, `print!`, `thread_local!`); a crate
//! above takes them with `#[macro_use] extern crate otw_platform;`.

#![cfg_attr(not(feature = "std"), no_std)]

// Only without std: with it, `alloc` at this crate's root is std's
// (`pub use ::std::*` below), as `std::alloc` is for every module above.
#[cfg(not(feature = "std"))]
#[macro_use]
extern crate alloc;

// Without std: its printing and thread-local macros, over this crate.
#[cfg(not(feature = "std"))]
#[macro_export]
macro_rules! eprintln {
    () => { $crate::_print(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::_print(format_args!("{}\n", format_args!($($arg)*))) };
}
#[cfg(not(feature = "std"))]
#[macro_export]
macro_rules! println {
    () => { $crate::_print(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::_print(format_args!("{}\n", format_args!($($arg)*))) };
}
#[cfg(not(feature = "std"))]
#[macro_export]
macro_rules! eprint {
    ($($arg:tt)*) => { $crate::_print(format_args!($($arg)*)) };
}
#[cfg(not(feature = "std"))]
#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => { $crate::_print(format_args!($($arg)*)) };
}
#[cfg(not(feature = "std"))]
#[macro_export]
macro_rules! thread_local {
    () => {};
    ($(#[$attr:meta])* $vis:vis static $name:ident : $t:ty = const $init:block; $($rest:tt)*) => {
        $crate::thread_local!($(#[$attr])* $vis static $name: $t = $init; $($rest)*);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident : $t:ty = $init:expr; $($rest:tt)*) => {
        $(#[$attr])* $vis static $name: $crate::thread::LocalKey<$t> =
            $crate::thread::LocalKey::new({ fn init() -> $t { $init } init });
        $crate::thread_local!($($rest)*);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident : $t:ty = $init:expr) => {
        $crate::thread_local!($(#[$attr])* $vis static $name: $t = $init;);
    };
}

#[cfg(feature = "std")]
pub use ::std::*;

// With std: std's printing macros, but each line formatted before std's
// lock of the stream is taken (#372). Std formats while it holds that
// lock (`Stderr`'s, or a test's output capture); a block refused in the
// middle (a `Display` that allocates) may give the thread up where it
// stands (`kernel::contain::host`, #366), and the lock, which the
// library's count of locks held does not see, would stay held: every
// other thread that prints would wait for ever. Formatted first, nothing
// is held while blocks are asked for; the write, which asks for none,
// counts as a lock held (`sync::locks_held`).
#[cfg(feature = "std")]
#[macro_export]
macro_rules! eprintln {
    () => { $crate::_print_err(::core::format_args!("\n")) };
    ($($arg:tt)*) => { $crate::_print_err(::core::format_args!("{}\n", ::core::format_args!($($arg)*))) };
}
#[cfg(feature = "std")]
#[macro_export]
macro_rules! eprint {
    ($($arg:tt)*) => { $crate::_print_err(::core::format_args!($($arg)*)) };
}
#[cfg(feature = "std")]
#[macro_export]
macro_rules! println {
    () => { $crate::_print_out(::core::format_args!("\n")) };
    ($($arg:tt)*) => { $crate::_print_out(::core::format_args!("{}\n", ::core::format_args!($($arg)*))) };
}
#[cfg(feature = "std")]
#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => { $crate::_print_out(::core::format_args!($($arg)*)) };
}

/// The line `args` makes, formatted with no lock held (see `eprintln!`).
#[cfg(feature = "std")]
fn formatted(args: ::core::fmt::Arguments<'_>) -> ::std::borrow::Cow<'static, str> {
    match args.as_str() {
        Some(text) => ::std::borrow::Cow::Borrowed(text),
        None => ::std::borrow::Cow::Owned(::std::fmt::format(args)),
    }
}

/// A write to std's stream, counted as a lock held while it lasts.
#[cfg(feature = "std")]
fn written(write: impl FnOnce()) {
    struct Counted;
    impl Drop for Counted {
        fn drop(&mut self) {
            host_sync::note_held(false);
        }
    }
    host_sync::note_held(true);
    let _counted = Counted;
    write();
}

/// For `eprint!` and `eprintln!` with std (see `eprintln!`).
#[cfg(feature = "std")]
#[doc(hidden)]
pub fn _print_err(args: ::core::fmt::Arguments<'_>) {
    let text = formatted(args);
    written(|| ::std::eprint!("{text}"));
}

/// For `print!` and `println!` with std (see `eprintln!`).
#[cfg(feature = "std")]
#[doc(hidden)]
pub fn _print_out(args: ::core::fmt::Arguments<'_>) {
    let text = formatted(args);
    written(|| ::std::print!("{text}"));
}

#[cfg(not(feature = "std"))]
mod bare;
#[cfg(feature = "std")]
mod host_sync;

/// The standard library's `sync`, with the library's locks counted per
/// thread (#366: see `host_sync`).
#[cfg(feature = "std")]
pub mod sync {
    pub use ::std::sync::*;
    pub use super::host_sync::{locks_held, Condvar, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
}
/// Where the host threads block and wake each other, counted per place
/// (`OTW_TRACE_BLOCKS`, #2318).
#[cfg(feature = "std")]
pub mod blocks;
/// (Nothing is counted on bare metal, where the kernel's own profile
/// tells: the places that note themselves cost nothing there.)
#[cfg(not(feature = "std"))]
pub mod blocks {
    #[inline(always)]
    pub fn note() {}
}
/// The standard library's `thread`, its sleeps, yields and parks counted
/// per place (#2318: see `blocks`).
#[cfg(feature = "std")]
pub mod thread {
    pub use ::std::thread::*;

    #[track_caller]
    pub fn sleep(time: ::std::time::Duration) {
        super::blocks::count(super::blocks::Kind::Sleep);
        ::std::thread::sleep(time)
    }

    #[track_caller]
    pub fn yield_now() {
        super::blocks::count(super::blocks::Kind::Yield);
        ::std::thread::yield_now()
    }

    #[track_caller]
    pub fn park() {
        super::blocks::count(super::blocks::Kind::Park);
        ::std::thread::park()
    }

    #[track_caller]
    pub fn park_timeout(time: ::std::time::Duration) {
        super::blocks::count(super::blocks::Kind::Park);
        ::std::thread::park_timeout(time)
    }
}
/// The standard library's `env`, with the library's reads of variables
/// counted per thread (#397: see `host_env`).
#[cfg(feature = "std")]
pub mod env {
    pub use ::std::env::*;
    pub use super::host_env::{reads, var, var_os};
}
#[cfg(feature = "std")]
mod host_env;
/// The standard library's `fs`, its changes to folders told to the
/// folder watches (#1831: see `host_fs`).
#[cfg(feature = "std")]
pub mod fs {
    pub use ::std::fs::*;
    pub use super::host_fs::{copy, create_dir, create_dir_all, hard_link, remove_dir, remove_dir_all, remove_file, rename, set_permissions, write};
}
#[cfg(feature = "std")]
mod host_fs;
pub mod fs_watch;
pub mod affinity;
pub mod barrier;
pub mod bluetooth;
pub mod bound_tcp;
pub mod file_pages;
pub mod filetime;
pub mod int_float;
pub mod lines;
pub mod load;
pub mod net_demux;
pub mod net_watch;
pub mod netcard;
pub mod open_files;
pub mod parallel;
pub mod shared_port;
pub mod tcp_end;
pub mod udp_reports;
pub mod wifi;
#[cfg(test)]
mod kernel_target;
/// Memory OTW makes in a size a program chose (#348), and the tests' heap.
pub mod sized;
#[cfg(not(feature = "std"))]
pub use bare::*;

/// Methods `std` adds to `core` types (floating point maths); empty with
/// `std`, which has them.
pub mod prelude {
    #[cfg(not(feature = "std"))]
    pub use super::bare::float::FloatExt;
    #[cfg(not(feature = "std"))]
    pub use alloc::{
        borrow::ToOwned,
        boxed::Box,
        string::{String, ToString},
        vec::Vec,
    };
}

/// Name what the running thread does, for a profile (the bare-metal
/// kernel's OTW_PROFILE), until the guard goes. Nothing with `std`.
pub fn doing(name: &'static str) -> Doing {
    #[cfg(not(feature = "std"))]
    return Doing(bare::system().tag(name));
    #[cfg(feature = "std")]
    {
        let _ = name;
        Doing(0)
    }
}

pub struct Doing(#[allow(dead_code)] usize);

impl Drop for Doing {
    fn drop(&mut self) {
        #[cfg(not(feature = "std"))]
        bare::system().untag(self.0);
    }
}

/// The running thread reads a file to fill pages of memory mapped from it
/// (a DLL's image, a view of a file: #1952, #1953), until the guard goes:
/// such reads go where the program's touches go, not on through the file,
/// and the bare-metal kernel's drive reads nothing ahead of them (#1973).
/// Nothing with `std`.
pub fn paging_in() -> PagingIn {
    #[cfg(not(feature = "std"))]
    return PagingIn(bare::system().page_in(true));
    #[cfg(feature = "std")]
    PagingIn(false)
}

pub struct PagingIn(#[allow(dead_code)] bool);

impl Drop for PagingIn {
    fn drop(&mut self) {
        #[cfg(not(feature = "std"))]
        bare::system().page_in(self.0);
    }
}

/// The tests run on a heap that, like the bare-metal kernel's, refuses a
/// block too large to give (Linux would promise it): #348.
#[cfg(test)]
#[global_allocator]
static TEST_HEAP: sized::TestHeap = sized::TestHeap;
