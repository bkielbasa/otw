//! The App Center's version, in its programs: `APP_CENTER_VERSION` for the
//! code (the crate's version unless the build sets APP_CENTER_VERSION),
//! and, for Windows, a version resource (VS_VERSION_INFO) linked into each
//! program, which is how OTW knows which App Center is installed. The
//! resource is compiled with llvm-mingw's windres (scripts/build-app-center.sh
//! puts it on PATH; WINDRES names another).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=APP_CENTER_VERSION");
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-changed=build.rs");
    let version = env::var("APP_CENTER_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| env::var("CARGO_PKG_VERSION").expect("cargo sets it"));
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
