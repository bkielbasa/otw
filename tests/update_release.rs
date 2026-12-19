//! The release workflow's manifest generator (scripts/make-update-manifest.py)
//! makes what OTW's verifier accepts: a test key pair, a manifest of fake
//! parts, signed by the script, checked by `otw_vm::update::manifest`.
//! Skipped where openssl or python3 is missing.

#[path = "common/test_dir.rs"]
mod test_dir;

use std::path::{Path, PathBuf};
use std::process::Command;

use otw_vm::update::{check, manifest, sha256};

fn have(tool: &str) -> bool {
    Command::new(tool).arg("--version").output().is_ok_and(|o| o.status.success()) || Command::new(tool).arg("version").output().is_ok_and(|o| o.status.success())
}

/// The test's folder, removed when it ends (passed or failed).
struct Temp(test_dir::TestDir);

fn run(command: &mut Command) {
    let output = command.output().expect("runs");
    assert!(output.status.success(), "{command:?}: {}", String::from_utf8_lossy(&output.stderr));
}

/// A test key pair: the PEM private key's path, and the raw public key.
fn key_pair(dir: &Path) -> (PathBuf, [u8; 32]) {
    let key = dir.join("test.pem");
    run(Command::new("openssl").args(["genpkey", "-algorithm", "ed25519", "-out"]).arg(&key));
    let der = Command::new("openssl").args(["pkey", "-pubout", "-outform", "DER", "-in"]).arg(&key).output().unwrap().stdout;
    let public: [u8; 32] = der[der.len() - 32..].try_into().unwrap();
    (key, public)
}

#[test]
fn the_generator_makes_manifests_the_verifier_accepts() {
    if !have("openssl") || !have("python3") {
        eprintln!("skipping: openssl or python3 missing");
        return;
    }
    let dir = Temp(test_dir::TestDir::new("release"));
    let assets = dir.0.join("dist");
    std::fs::create_dir_all(&assets).unwrap();
    let (key, public) = key_pair(&dir.0);
    let kernel = vec![0x4Du8; 300_000];
    std::fs::write(assets.join("otw-kernel.efi"), &kernel).unwrap();
    std::fs::write(assets.join("app-center.exe"), b"app center").unwrap();
    std::fs::write(assets.join("libunwind.dll"), b"unwind").unwrap();
    let notes = dir.0.join("notes.md");
    std::fs::write(&notes, "## What's new\n\n- Updates from GitHub releases.\n- Faster start.\n").unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/make-update-manifest.py");
    run(Command::new("python3")
        .arg("-I")
        .arg(&script)
        .args(["--release", "v0.2.0", "--out"])
        .arg(&assets)
        .arg("--key")
        .arg(&key)
        .arg("--notes-file")
        .arg(&notes)
        .args(["--notes-url", "https://github.com/bkielbasa/otw/releases/tag/v0.2.0", "--published", "2026-12-01T10:00:00Z"])
        .args(["--part", "kernel", "OTW", "0.2.0"])
        .arg(assets.join("otw-kernel.efi"))
        .args(["--part", "app-center", "App Center", "0.1.1"])
        .arg(assets.join("app-center.exe"))
        .arg(assets.join("libunwind.dll")));

    let json = std::fs::read(assets.join("otw-update.json")).unwrap();
    let signature = std::fs::read(assets.join("otw-update.json.sig")).unwrap();
    let found = manifest::verify(&json, &signature, &public).expect("the verifier accepts it");
    assert_eq!(found.release, "v0.2.0");
    assert_eq!(found.published, "2026-12-01T10:00:00Z");
    assert!(found.notes.contains("Updates from GitHub releases."), "{}", found.notes);
    assert_eq!(found.notes_url, "https://github.com/bkielbasa/otw/releases/tag/v0.2.0");
    assert_eq!(found.parts.len(), 2);
    let kernel_part = &found.parts[0];
    assert_eq!((kernel_part.id.as_str(), kernel_part.name.as_str(), kernel_part.version.as_str()), ("kernel", "OTW", "0.2.0"));
    assert_eq!(kernel_part.files[0].name, "otw-kernel.efi");
    assert_eq!(kernel_part.files[0].sha256, sha256::digest(&kernel));
    assert!(kernel_part.files[0].check(&kernel).is_ok());
    assert_eq!(found.parts[1].files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["app-center.exe", "libunwind.dll"]);
    // What an OTW 0.1.0 with App Center 0.1.0 is offered.
    let installed = check::Installed { kernel: "0.1.0".into(), app_center_installed: true, app_center: Some("0.1.0".into()) };
    assert_eq!(check::offers(&found, &installed, &[], false).len(), 2);

    // Another key's signature, or a changed manifest, is refused.
    let other_dir = dir.0.join("other");
    std::fs::create_dir_all(&other_dir).unwrap();
    let (_, other) = key_pair(&other_dir);
    assert_eq!(manifest::verify(&json, &signature, &other), Err(manifest::Refused::Signature));
    let mut changed = json.clone();
    let at = changed.windows(5).position(|w| w == b"0.2.0").unwrap();
    changed[at + 4] = b'9';
    assert_eq!(manifest::verify(&changed, &signature, &public), Err(manifest::Refused::Signature));

    // ARM64 manifest in the same dist/ folder, mapping arch-suffixed assets to their installed names.
    std::fs::write(assets.join("otw-kernel-aarch64.efi"), b"arm64 kernel").unwrap();
    std::fs::write(assets.join("app-center-aarch64.exe"), b"arm64 app center").unwrap();
    std::fs::write(assets.join("libunwind-aarch64.dll"), b"arm64 unwind").unwrap();
    run(Command::new("python3")
        .arg("-I")
        .arg(&script)
        .args(["--release", "v0.2.0", "--manifest-name", "otw-update-aarch64.json", "--out"])
        .arg(&assets)
        .arg("--key")
        .arg(&key)
        .args(["--part", "kernel", "OTW", "0.2.0"])
        .arg(assets.join("otw-kernel-aarch64.efi"))
        .args(["--part", "app-center", "App Center", "0.1.1"])
        .arg(format!("{}:app-center.exe", assets.join("app-center-aarch64.exe").display()))
        .arg(format!("{}:libunwind.dll", assets.join("libunwind-aarch64.dll").display())));
    let arm_json = std::fs::read(assets.join("otw-update-aarch64.json")).unwrap();
    let arm_sig = std::fs::read(assets.join("otw-update-aarch64.json.sig")).unwrap();
    let arm_found = manifest::verify(&arm_json, &arm_sig, &public).expect("the verifier accepts the ARM64 manifest");
    assert_eq!(arm_found.parts[0].files[0].name, "otw-kernel-aarch64.efi");
    assert_eq!(arm_found.parts[0].files[0].install_name(), "otw-kernel-aarch64.efi");
    assert_eq!(arm_found.parts[1].files[0].name, "app-center-aarch64.exe");
    assert_eq!(arm_found.parts[1].files[0].install_name(), "app-center.exe");
    assert_eq!(arm_found.parts[1].files[1].name, "libunwind-aarch64.dll");
    assert_eq!(arm_found.parts[1].files[1].install_name(), "libunwind.dll");
}

#[test]
fn the_generator_refuses_unsafe_names() {
    if !have("openssl") || !have("python3") {
        eprintln!("skipping: openssl or python3 missing");
        return;
    }
    let dir = Temp(test_dir::TestDir::new("release-bad"));
    std::fs::create_dir_all(&dir.0).unwrap();
    let (key, _) = key_pair(&dir.0);
    std::fs::write(dir.0.join("k.efi"), b"k").unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/make-update-manifest.py");
    for (release, version) in [("v0.2/0", "0.2.0"), ("v0.2.0", "latest")] {
        let status = Command::new("python3")
            .arg("-I")
            .arg(&script)
            .args(["--release", release, "--out"])
            .arg(&dir.0)
            .arg("--key")
            .arg(&key)
            .args(["--part", "kernel", "OTW", version])
            .arg(dir.0.join("k.efi"))
            .output()
            .unwrap();
        assert!(!status.status.success(), "{release} {version}");
    }
}

/// A kernel image of build `timestamp` (the PE header the script reads).
fn pe_kernel(timestamp: u32) -> Vec<u8> {
    let mut image = vec![0u8; 0x60];
    image[..2].copy_from_slice(b"MZ");
    image[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(b"PE\0\0");
    image[0x48..0x4C].copy_from_slice(&timestamp.to_le_bytes());
    image.extend_from_slice(&[0x4D; 1000]);
    image
}

#[test]
fn the_kernel_part_carries_its_own_symbol_file_after_the_kernel() {
    if !have("openssl") || !have("python3") {
        eprintln!("skipping: openssl or python3 missing");
        return;
    }
    let dir = Temp(test_dir::TestDir::new("release-sym"));
    let assets = dir.0.join("dist");
    std::fs::create_dir_all(&assets).unwrap();
    let (key, public) = key_pair(&dir.0);
    let kernel = pe_kernel(0x6000_0001);
    let symbols = b"OTW-SYMBOLS 60000001\n1000 efi_main\n".to_vec();
    std::fs::write(assets.join("otw-kernel.efi"), &kernel).unwrap();
    std::fs::write(assets.join("otw-kernel.sym"), &symbols).unwrap();
    std::fs::write(assets.join("other.sym"), b"OTW-SYMBOLS 5fffffff\n1000 efi_main\n").unwrap();
    std::fs::write(assets.join("broken.sym"), b"not symbols").unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/make-update-manifest.py");
    let make = |files: &[&str]| {
        let mut command = Command::new("python3");
        command.arg("-I").arg(&script).args(["--release", "v0.2.0", "--out"]).arg(&assets).arg("--key").arg(&key).args(["--part", "kernel", "OTW", "0.2.0"]);
        for file in files {
            command.arg(assets.join(file));
        }
        command.output().unwrap()
    };
    let made = make(&["otw-kernel.efi", "otw-kernel.sym"]);
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    let json = std::fs::read(assets.join("otw-update.json")).unwrap();
    let signature = std::fs::read(assets.join("otw-update.json.sig")).unwrap();
    let found = manifest::verify(&json, &signature, &public).expect("the verifier accepts it");
    // The signature covers the symbol file through its SHA-256; the kernel
    // stays first, the file an OTW from before #486 stages.
    let files = &found.parts[0].files;
    assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["otw-kernel.efi", "otw-kernel.sym"]);
    assert!(files[0].check(&kernel).is_ok());
    assert!(files[1].check(&symbols).is_ok());
    assert!(files[1].check(b"OTW-SYMBOLS 60000001\n1000 evil\n").is_err());
    // Another build's symbol file, one that is none, or the symbols first:
    // no manifest.
    for wrong in [&["otw-kernel.efi", "other.sym"][..], &["otw-kernel.efi", "broken.sym"], &["otw-kernel.sym", "otw-kernel.efi"]] {
        let made = make(wrong);
        assert!(!made.status.success(), "{wrong:?}");
    }
}
