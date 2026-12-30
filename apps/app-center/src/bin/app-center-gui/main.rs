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
mod background;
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
    if let Some(code) = app_center::winsys::helper_main() {
        std::process::exit(code);
    }
    // Started by OTW's Get started page (app_center::starter): no window.
    if let Some(code) = app_center::starter::main() {
        std::process::exit(code);
    }
    // Started by OTW's Components page, or by itself, elevated, to
    // install what the page asked for (app_center::components): no window.
    if let Some(code) = app_center::winsys::components::main() {
        std::process::exit(code);
    }
    use app_center::update_check::{mode, Mode};
    match mode(std::env::args().skip(1)) {
        // At log-on: the daily check for app updates, out of sight.
        Mode::Background => background::run(),
        // The window, on the page asked for (`--updates`, `--page NAME`).
        mode => window::run(mode.page()),
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "app-center-gui is a Win32 program and needs Windows or OTW. \
         On this system, use the `app-center` command line instead."
    );
    std::process::exit(1);
}
