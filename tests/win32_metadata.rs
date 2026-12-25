//! The checks against the Win32 metadata's tables (scripts/win32-metadata,
//! #2125, #2127): the generator's and the checkers' self-tests, then
//! the checks themselves (each well under a second, no build). Skipped
//! where python3 is missing. The argument counts' own test, which asks
//! OTW's real chains, is `src/leaves/arg_counts_tests.rs`.

use std::path::Path;
use std::process::Command;

fn script(name: &str, args: &[&str]) {
    let ok = Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping: python3 missing");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = Command::new("python3").arg("-I").arg(root.join("scripts").join(name)).args(args).current_dir(root).output().unwrap();
    assert!(out.status.success(), "{name} {args:?}:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

#[test]
fn the_generator_reads_metadata_it_wrote() {
    script("win32-pointers.py", &["--self-test"]);
}

#[test]
fn every_argument_count_difference_is_allowed_or_an_issues() {
    script("arg-counts.py", &["--self-test"]);
    script("arg-counts.py", &["--check"]);
}

#[test]
fn every_layout_is_the_metadatas_or_allowed() {
    script("struct-offsets.py", &["--self-test"]);
    script("struct-offsets.py", &["--check"]);
}
