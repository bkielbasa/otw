//! `otw-update.exe`: downloads OTW's updates for its shell (see
//! `app_center::fetch`). A Windows program without a console: OTW starts
//! it in the background and reads its status file.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (status, jobs) = match app_center::fetch::parse_args(&args) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("otw-update: {error}");
            std::process::exit(2);
        }
    };
    let http = app_center::source::Http::new();
    if let Err(error) = app_center::fetch::run(&http, &status, &jobs) {
        eprintln!("otw-update: {error}");
        std::process::exit(1);
    }
}
