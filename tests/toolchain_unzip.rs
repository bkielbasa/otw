//! scripts/toolchain.sh's `otw_unzip`, which extracts llvm-mingw's Windows
//! zip: Git for Windows has no `unzip`, so the ARM64 guests' build failed
//! there with "unzip: command not found" (#331). It uses `unzip`, else
//! Windows' own `tar.exe`, else Python's zipfile.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// The shell the scripts run in (Git's bash on Windows, as in
/// tests/arm64_guests.rs: System32's bash is WSL's).
fn bash() -> Command {
    if let Some(bash) = std::env::var_os("OTW_BASH") {
        return Command::new(bash);
    }
    if cfg!(windows) {
        let git = Path::new(r"C:\Program Files\Git\bin\bash.exe");
        if git.is_file() {
            return Command::new(git);
        }
    }
    Command::new("bash")
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A zip of stored (uncompressed) files, as llvm-mingw's zip holds
/// `llvm-mingw-*/bin/...`.
fn stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut zip, mut central) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let offset = zip.len() as u32;
        let crc = crc32(data);
        let header = |signature: u32, central: bool| {
            let mut h = signature.to_le_bytes().to_vec();
            if central {
                h.extend(20u16.to_le_bytes()); // made by
            }
            h.extend(20u16.to_le_bytes()); // needed
            h.extend([0u8; 2]); // flags
            h.extend([0u8; 2]); // stored
            h.extend([0u8; 4]); // time, date
            h.extend(crc.to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend([0u8; 2]); // extra
            if central {
                h.extend([0u8; 6]); // comment, disk, internal attributes
                h.extend([0u8; 4]); // external attributes
                h.extend(offset.to_le_bytes());
            }
            h.extend(name.as_bytes());
            h
        };
        zip.extend(header(0x0403_4B50, false));
        zip.extend(*data);
        central.extend(header(0x0201_4B50, true));
    }
    let start = zip.len() as u32;
    let count = files.len() as u16;
    zip.extend(&central);
    zip.extend(0x0605_4B50u32.to_le_bytes());
    zip.extend([0u8; 4]);
    zip.extend(count.to_le_bytes());
    zip.extend(count.to_le_bytes());
    zip.extend((central.len() as u32).to_le_bytes());
    zip.extend(start.to_le_bytes());
    zip.extend([0u8; 2]);
    zip
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("otw-unzip-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A path as the bash running the script sees it (`C:\x` is `/c/x` in
/// Git's bash).
fn shell_path(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    match path.as_bytes() {
        [drive, b':', b'/', ..] if cfg!(windows) => {
            format!("/{}{}", (*drive as char).to_ascii_lowercase(), &path[2..])
        }
        _ => path,
    }
}

/// Extracts a two-file zip with `otw_unzip` after `setup` (bash run before
/// it, e.g. to hide tools), and checks both files.
fn extracts(tag: &str, setup: &str) {
    let dir = scratch(tag);
    let zip = dir.join("llvm-mingw.zip");
    fs::write(
        &zip,
        stored_zip(&[
            ("llvm-mingw-test/bin/aarch64-w64-mingw32-clang", b"#!/bin/sh\necho clang\n"),
            ("llvm-mingw-test/README", b"llvm-mingw\n"),
        ]),
    )
    .unwrap();
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/toolchain.sh");
    let output = bash()
        .arg("-c")
        .arg(format!(
            "set -eu; source \"$1\"; {setup}; otw_unzip \"$2\" \"$3\"",
        ))
        .arg("otw-unzip")
        .arg(shell_path(&script))
        .arg(shell_path(&zip))
        .arg(shell_path(&out))
        .output()
        .expect("run bash");
    assert!(
        output.status.success(),
        "otw_unzip failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read(out.join("llvm-mingw-test/bin/aarch64-w64-mingw32-clang")).unwrap(),
        b"#!/bin/sh\necho clang\n"
    );
    assert_eq!(fs::read(out.join("llvm-mingw-test/README")).unwrap(), b"llvm-mingw\n");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_zip_is_extracted_with_what_the_host_has() {
    extracts("host", "true");
}

/// Without `unzip` and without Windows' tar.exe (a Unix host whose PATH
/// holds only Python): Python's zipfile extracts it.
#[test]
#[cfg(unix)]
fn a_zip_is_extracted_without_unzip() {
    let Some(python) = ["python3", "python"].iter().find_map(|name| {
        let found = Command::new("sh").arg("-c").arg(format!("command -v {name}")).output().ok()?;
        let path = String::from_utf8(found.stdout).ok()?.trim().to_owned();
        (found.status.success() && !path.is_empty()).then_some(path)
    }) else {
        eprintln!("skipping: no Python on this host");
        return;
    };
    let bin = scratch("path");
    std::os::unix::fs::symlink(&python, bin.join("python3")).unwrap();
    extracts("python", &format!("unset SYSTEMROOT; PATH={}; if command -v unzip; then exit 9; fi", bin.display()));
    let _ = fs::remove_dir_all(&bin);
}
