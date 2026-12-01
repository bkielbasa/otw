//! OTW's version, for `update::VERSION` (OTW_BUILD_VERSION).
//!
//! A release is built with OTW_VERSION (the release workflow sets it from
//! the tag: "0.2.0"). Any other build is a development build and says so
//! in its build metadata: the last release tag it descends from and how
//! far ("0.2.0+dev.15.gabc1234", from `git describe`), or, without git or
//! tags, the crate's version and "+dev". Updates compare versions without
//! the build metadata, so a build of master made after v0.2.0 is not
//! offered v0.2.0 again (issue #98).

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "src/update/describe.rs"]
mod describe;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/update/describe.rs");
    println!("cargo:rerun-if-env-changed=OTW_VERSION");
    let version = match std::env::var("OTW_VERSION") {
        Ok(version) if !version.trim().is_empty() => version.trim().trim_start_matches('v').to_string(),
        _ => development_version(),
    };
    println!("cargo:rustc-env=OTW_BUILD_VERSION={version}");
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn development_version() -> String {
    let package = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
    // Built again when the commit or the tags change.
    for (kind, path) in [("--git-dir", "HEAD"), ("--git-common-dir", "packed-refs"), ("--git-common-dir", "refs/tags")] {
        if let Some(git_dir) = git(&dir, &["rev-parse", kind]) {
            println!("cargo:rerun-if-changed={}", dir.join(git_dir).join(path).display());
        }
    }
    if let (Some(common), Some(head)) = (git(&dir, &["rev-parse", "--git-common-dir"]), git(&dir, &["symbolic-ref", "-q", "HEAD"])) {
        println!("cargo:rerun-if-changed={}", dir.join(common).join(head).display());
    }
    git(&dir, &["describe", "--tags", "--long", "--match", "v[0-9]*"])
        .as_deref()
        .and_then(describe::split)
        .map(|(tag, commits, hash)| format!("{tag}+dev.{commits}.{hash}"))
        .unwrap_or_else(|| format!("{package}+dev"))
}
