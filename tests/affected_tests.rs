//! scripts/affected-tests.py (#406), which picks the tests a change can
//! affect for verify.sh and CI: its own self-test (a made-up workspace),
//! then a few changes against this workspace (cargo metadata, the
//! committed table of real-program tests, the module graph). No VM, no
//! build. Skipped where python3 is missing.

use std::path::Path;
use std::process::Command;

fn python() -> Option<Command> {
    let ok = Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping: python3 missing");
        return None;
    }
    let mut c = Command::new("python3");
    c.arg("-I").arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/affected-tests.py"));
    c.current_dir(env!("CARGO_MANIFEST_DIR"));
    c.env("CARGO", option_env!("CARGO").unwrap_or("cargo"));
    Some(c)
}

/// The selection for these files: (cargo test's arguments, the
/// real-program test files or "ALL").
fn select(files: &[&str]) -> Option<(String, String)> {
    let run = |format: &str| {
        let mut c = python()?;
        let out = c.args(["--format", format, "--files"]).args(files).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Some(String::from_utf8(out.stdout).unwrap().trim().to_string())
    };
    Some((run("cargo")?, run("real")?))
}

#[test]
fn self_test() {
    let Some(mut c) = python() else { return };
    let out = c.arg("--self-test").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn documentation_runs_nothing() {
    let Some((cargo, real)) = select(&["blog/README.md", "docs/crate-split.md", "README.md"]) else { return };
    assert_eq!((cargo.as_str(), real.as_str()), ("", ""));
}

#[test]
fn the_lock_file_runs_everything() {
    let Some((cargo, real)) = select(&["Cargo.lock"]) else { return };
    assert_eq!((cargo.as_str(), real.as_str()), ("--workspace", "ALL"));
}

#[test]
fn the_kernel_runs_its_users_and_every_real_program() {
    let Some((cargo, real)) = select(&["crates/otw-kernel/src/lib.rs"]) else { return };
    assert!(cargo == "--workspace" || cargo.split_whitespace().any(|a| a == "otw-kernel"), "{cargo}");
    assert!(cargo.contains("otw-vm") || cargo == "--workspace", "{cargo}");
    assert_eq!(real, "ALL");
}

#[test]
fn direct3d_runs_the_programs_that_draw_with_it() {
    // Before #405 Direct3D 11 is a module of otw-vm, after it a crate.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let file = ["src/win32/d3d11/pipeline.rs", "crates/otw-win32-gfx3d/src/lib.rs"]
        .into_iter()
        .find(|f| root.join(f).exists())
        .expect("Direct3D 11 is somewhere");
    let Some((cargo, real)) = select(&[file]) else { return };
    assert!(cargo.contains("otw-vm"), "{cargo}");
    let real: Vec<&str> = real.lines().collect();
    assert!(real.contains(&"firefox_start") && real.contains(&"vlc_play"), "{real:?}");
    assert!(!real.contains(&"notepadpp_setup"), "{real:?}");
}

#[test]
fn a_test_file_runs_itself() {
    // A real-program test of the table that is still there (#893 replaces
    // them with unit tests, file by file): it runs itself. A test that is
    // not one of them runs no real-program test.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let table = std::fs::read_to_string(root.join("tests/real-test-dlls.tsv")).unwrap();
    let left = table.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('\t').next()).find(|name| root.join(format!("tests/{name}.rs")).is_file());
    if let Some(name) = left {
        let Some((cargo, real)) = select(&[&format!("tests/{name}.rs")]) else { return };
        assert!(cargo.contains("-p otw-vm"), "{cargo}");
        assert_eq!(real, name);
    }
    let Some((cargo, real)) = select(&["tests/layering.rs"]) else { return };
    assert!(cargo.contains("-p otw-vm"), "{cargo}");
    assert_eq!(real, "");
}
