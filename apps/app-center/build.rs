//! The App Center's version, in its programs: `APP_CENTER_VERSION` for the
//! code (what the build sets as APP_CENTER_VERSION; else the crate's, with
//! the build metadata a development kernel has, "0.1.0+dev.15.gabc1234",
//! from `git describe`, so that an update repository of development builds
//! offers a newer one, #1782), and, for Windows, a version resource
//! (VS_VERSION_INFO) linked into each program, which is how OTW knows which
//! App Center is installed. The resource is compiled with llvm-mingw's
//! windres (scripts/build-app-center.sh puts it on PATH; WINDRES names
//! another).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "../../crates/otw-fs/src/update/describe.rs"]
mod describe;

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// The crate's version with the commits since the last release tag
/// ("0.1.0+dev.15.gabc1234"), as the kernel's build.rs makes its own; the
/// crate's version alone without git or tags.
fn development_version(package: &str) -> String {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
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
        .map(|(_, commits, hash)| format!("{package}+dev.{commits}.{hash}"))
        .unwrap_or_else(|| package.to_string())
}

fn main() {
    println!("cargo:rerun-if-env-changed=APP_CENTER_VERSION");
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-changed=build.rs");
    let version = env::var("APP_CENTER_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| development_version(&env::var("CARGO_PKG_VERSION").expect("cargo sets it")));
    println!("cargo:rustc-env=APP_CENTER_VERSION={version}");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let numbers: Vec<u16> = version
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
        .map(|n| n.parse().unwrap_or(0))
        .chain(std::iter::repeat(0))
        .take(4)
        .collect();
    let numeric = format!("{},{},{},{}", numbers[0], numbers[1], numbers[2], numbers[3]);
    let rc = format!(
        r#"1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "OTW"
      VALUE "FileDescription", "OTW App Center"
      VALUE "FileVersion", "{version}"
      VALUE "ProductName", "OTW App Center"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets it"));
    let source = out.join("version.rc");
    let object = out.join("version.o");
    fs::write(&source, rc).expect("write version.rc");
    let windres = env::var("WINDRES").unwrap_or_else(|_| String::from("x86_64-w64-mingw32-windres"));
    let status = Command::new(&windres)
        .arg(&source)
        .args(["-O", "coff", "-o"])
        .arg(&object)
        .status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", object.display()),
        _ => panic!("{windres} could not compile the version resource (scripts/build-app-center.sh puts llvm-mingw on PATH)"),
    }
}
