//! scripts/toolchain.sh's fetch of llvm-mingw, which the ARM64 guests' and
//! the App Center's builds share (#331):
//! - `otw_unzip` extracts llvm-mingw's Windows zip: Git for Windows has no
//!   `unzip` ("unzip: command not found"). It uses `unzip`, else Windows'
//!   own `tar.exe`, else Python's zipfile.
//! - `ensure_llvm_mingw` from several processes at once fetches it once:
//!   the two builds, started by tests running in parallel, downloaded into
//!   one file and unpacked over each other, which Windows refused ("Can't
//!   unlink already-existing object").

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

/// Four builds asking for llvm-mingw at once (from an archive at a
/// `file://` URL): one fetches it, the others wait and find it, and all
/// four get the same complete installation.
#[test]
fn builds_asking_at_once_fetch_llvm_mingw_once() {
    let dir = scratch("fetch");
    let exe = if cfg!(windows) { ".exe" } else { "" };
    let tools = [format!("aarch64-w64-mingw32-clang{exe}"), format!("x86_64-w64-mingw32-clang{exe}")];
    let archive = if cfg!(windows) {
        let names: Vec<String> = tools.iter().map(|tool| format!("llvm-mingw-test/bin/{tool}")).collect();
        let files: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), &b"MZ"[..])).collect();
        let zip = dir.join("llvm-mingw-test-ucrt-x86_64.zip");
        fs::write(&zip, stored_zip(&files)).unwrap();
        zip
    } else {
        let bin = dir.join("src/llvm-mingw-test/bin");
        fs::create_dir_all(&bin).unwrap();
        for tool in &tools {
            fs::write(bin.join(tool), "#!/bin/sh\n").unwrap();
        }
        let tar = dir.join("llvm-mingw-test-ucrt-ubuntu-22.04-x86_64.tar.xz");
        let made = bash()
            .arg("-c")
            .arg("chmod +x \"$1\"/llvm-mingw-test/bin/* && tar -cJf \"$2\" -C \"$1\" llvm-mingw-test")
            .arg("tar")
            .arg(shell_path(&dir.join("src")))
            .arg(shell_path(&tar))
            .status()
            .expect("run tar");
        assert!(made.success(), "tar -cJf: {made}");
        tar
    };
    let toolchain = dir.join("toolchain");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/toolchain.sh");
    let builds: Vec<_> = (0..4)
        .map(|_| {
            bash()
                .arg("-c")
                .arg(concat!(
                    "set -eu; source \"$1\"; ",
                    "if command -v cygpath >/dev/null; then url=\"file:///$(cygpath -m \"$2\")\"; else url=\"file://$2\"; fi; ",
                    "OTW_LLVM_MINGW_URL=\"$url\" ensure_llvm_mingw; echo \"$MINGW\"",
                ))
                .arg("ensure-llvm-mingw")
                .arg(shell_path(&script))
                .arg(shell_path(&archive))
                .env("OTW_TOOLCHAIN_DIR", shell_path(&toolchain))
                .env_remove("OTW_LLVM_MINGW")
                .env_remove("OTW_NO_FETCH")
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("run bash")
        })
        .collect();
    let mut found = Vec::new();
    let mut fetches = 0;
    for build in builds {
        let output = build.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "ensure_llvm_mingw failed ({}): {stderr}", output.status);
        fetches += stderr.matches("==> fetching").count();
        found.push(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    assert_eq!(fetches, 1, "fetched once, by one of the four");
    assert!(found.iter().all(|mingw| mingw.ends_with("/llvm-mingw-test")), "{found:?}");
    assert!(found.windows(2).all(|pair| pair[0] == pair[1]), "{found:?}");
    let installed = toolchain.join("llvm-mingw-test");
    for tool in &tools {
        assert!(installed.join("bin").join(tool).is_file(), "{tool}");
    }
    assert!(!installed.join("llvm-mingw-test").exists(), "moved into itself");
    let left: Vec<String> = fs::read_dir(&toolchain)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["llvm-mingw-test"], "no lock or unpacking folder left");
    let _ = fs::remove_dir_all(&dir);
}

/// The fetch's lock holds where `mkdir` says yes to a directory that is
/// already there (#430): uutils' mkdir, Ubuntu's coreutils from 25.10 on,
/// looks and then creates, and two of four builds racing for a `mkdir`
/// lock both took it there. With the lock already held and such a `mkdir`
/// first on PATH, `ensure_llvm_mingw` waits for the holder (here until it
/// takes over a lock held past OTW_FETCH_WAIT) instead of fetching at once.
#[test]
#[cfg(unix)]
fn a_held_fetch_lock_is_waited_for_where_mkdir_says_yes_to_an_existing_directory() {
    let dir = scratch("held");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let mkdir = bin.join("mkdir");
    // mkdir as uutils' acts when another process makes the directory
    // between its look and its create: success.
    fs::write(&mkdir, "#!/bin/sh\nfor d; do case $d in -*) ;; *) [ -d \"$d\" ] && exit 0;; esac; done\nexec /bin/mkdir \"$@\"\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&mkdir, fs::Permissions::from_mode(0o755)).unwrap();
    let src = dir.join("src/llvm-mingw-test/bin");
    fs::create_dir_all(&src).unwrap();
    for tool in ["aarch64-w64-mingw32-clang", "x86_64-w64-mingw32-clang"] {
        fs::write(src.join(tool), "#!/bin/sh\n").unwrap();
        fs::set_permissions(src.join(tool), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let tar = dir.join("llvm-mingw-test.tar.xz");
    assert!(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(dir.join("src")).arg("llvm-mingw-test").status().unwrap().success());
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/toolchain.sh");
    let toolchain = dir.join("toolchain");
    // Held as an older version held it (a directory), and as this one does.
    for held in ["dir", "file"] {
        let _ = fs::remove_dir_all(&toolchain);
        fs::create_dir_all(&toolchain).unwrap();
        let lock = toolchain.join(".fetch.lock");
        if held == "dir" {
            fs::create_dir(&lock).unwrap();
        } else {
            fs::write(&lock, "").unwrap();
        }
        let output = bash()
            .arg("-c")
            .arg("set -eu; PATH=\"$3:$PATH\"; source \"$1\"; OTW_LLVM_MINGW_URL=\"file://$2\" ensure_llvm_mingw; echo \"$MINGW\"")
            .arg("ensure-llvm-mingw")
            .arg(&script)
            .arg(&tar)
            .arg(&bin)
            .env("OTW_TOOLCHAIN_DIR", &toolchain)
            .env("OTW_FETCH_WAIT", "1")
            .env_remove("OTW_LLVM_MINGW")
            .env_remove("OTW_NO_FETCH")
            .output()
            .expect("run bash");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{held}: ensure_llvm_mingw failed ({}): {stderr}", output.status);
        let (taken, fetched) = (stderr.find("taking over").unwrap_or_else(|| panic!("{held}: did not wait for the lock: {stderr}")), stderr.find("==> fetching").unwrap());
        assert!(taken < fetched, "{held}: {stderr}");
        assert!(String::from_utf8_lossy(&output.stdout).trim().ends_with("/llvm-mingw-test"));
        assert!(!lock.exists(), "{held}: lock left");
    }
    let _ = fs::remove_dir_all(&dir);
}
