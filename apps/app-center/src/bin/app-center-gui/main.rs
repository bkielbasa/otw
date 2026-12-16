//! `app-center-gui`: the graphical App Center.
//!
//! Everything it shows and decides lives in `app_center::ui` (plain Rust,
//! unit-tested on any system); this binary is the thin Win32 layer around
//! it: a custom-painted window (`window`), GDI drawing helpers (`gdi`),
//! worker threads for the network (`worker`) and the shell (`shell`).

#![cfg_attr(windows, windows_subsystem = "windows")]

/// Allocations from big blocks of the program's own (see Cargo.toml), not
/// a system heap call each.
#[cfg(windows)]
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[cfg(windows)]
mod gdi;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod window;
#[cfg(windows)]
mod worker;

#[cfg(windows)]
fn main() {
    // Started elevated by itself to run several installers with one
    // request for an administrator's rights (app_center::batch).
    let args: Vec<String> = std::env::args().collect();
    if let Some((plan, results)) = app_center::batch::helper_args(&args) {
        let failed = app_center::winsys::run_batch_helper(
            std::path::Path::new(&plan),
            std::path::Path::new(&results),
        );
        std::process::exit(failed.min(i32::MAX as u32) as i32);
    }
    window::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "app-center-gui is a Win32 program and needs Windows or OTW. \
         On this system, use the `app-center` command line instead."
    );
    std::process::exit(1);
}
