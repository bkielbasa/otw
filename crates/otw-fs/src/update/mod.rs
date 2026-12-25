//! Updates of OTW's own parts from its GitHub releases.
//!
//! The parts are the kernel (`EFI\BOOT\BOOTX64.EFI` on `x86_64`,
//! `EFI\BOOT\BOOTAA64.EFI` on `aarch64`, which has the shell and Settings
//! in it) and the App Center (`C:\Program Files\App Center`). Each release
//! has every part's files as assets, and a manifest of them ([`manifest`])
//! for each architecture (`otw-update.json` on `x86_64`,
//! `otw-update-aarch64.json` on `aarch64`) signed with OTW's release key
//! (Ed25519, [`RELEASE_KEY`]). OTW downloads its manifest and signature
//! from the latest release (`<base>/latest/download/<manifest>`, `.sig`),
//! and the files from that release (`<base>/download/<tag>/<name>`), where
//! `<base>` is [`base_url`].
//!
//! The downloads go through a Windows helper (`otw-update.exe`, made with
//! the App Center), which has HTTPS (rustls with compiled-in roots, as the
//! App Center has) and follows GitHub's redirects to its asset servers.
//! What it brings is trusted only through the signature: the manifest's
//! signature and each file's size and SHA-256 are checked here, in OTW,
//! on the bytes that are then installed.
//!
//! [`boot`] keeps the kernel's update across restarts (staging, the trial
//! start, rollback); [`check`] decides when to look and what is new;
//! [`repos`] is where to look (the releases, and repositories an
//! administrator added, each with its own key, #1769); [`packed`] and
//! [`unpack`] are the packed kernel the ESP holds, [`room`] whether an
//! update fits there (#1782).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod boot;
pub mod check;
pub mod describe;
pub mod failed;
pub mod json;
pub mod manifest;
#[cfg(feature = "std")]
pub mod packed;
pub mod repos;
#[cfg(feature = "std")]
pub mod room;
pub mod sha256;
#[cfg(feature = "std")]
pub mod unpack;
pub mod version;

/// The version of this OTW (the kernel, the shell and Settings), from
/// build.rs: a release's ("0.2.0", OTW_VERSION when it was built), or a
/// development build's, which says so ("0.2.0+dev.15.gabc1234": the
/// last release and the commits since; "0.1.0+dev" without git).
pub const VERSION: &str = env!("OTW_BUILD_VERSION");

/// OTW's release key: the public half of the Ed25519 key the release
/// workflow signs manifests with.
pub const RELEASE_KEY_HEX: &str = "82e0ada28b11c0989e2d07cb053a9888ea5f56ef4da2874d3ba46b9a0e231cc2";

/// Where releases are.
pub const RELEASES: &str = "https://github.com/bkielbasa/otw/releases";

/// The key manifests must be signed with: OTW's release key, or, in a test
/// build, the one OTW_UPDATE_KEY names (64 hex digits) at build time.
pub fn release_key() -> [u8; 32] {
    option_env!("OTW_UPDATE_KEY")
        .and_then(sha256::from_hex::<32>)
        .or_else(|| sha256::from_hex::<32>(RELEASE_KEY_HEX))
        .expect("the release key is 64 hex digits")
}

/// Where the releases are looked for: GitHub's, or, in a test build, the
/// server OTW_UPDATE_URL names at build time (`http://10.0.2.2:8000/releases`).
pub fn base_url() -> &'static str {
    option_env!("OTW_UPDATE_URL").unwrap_or(RELEASES).trim_end_matches('/')
}

/// The manifest of the latest release, and its signature.
pub fn manifest_urls(base: &str) -> (String, String) {
    (format!("{base}/latest/download/{MANIFEST}"), format!("{base}/latest/download/{SIGNATURE}"))
}

/// A file of release `release`.
pub fn file_url(base: &str, release: &str, name: &str) -> String {
    format!("{base}/download/{release}/{name}")
}

/// The manifest and signature asset names for `arch`.
pub const fn manifest_for_arch(arch: &str) -> (&'static str, &'static str) {
    if matches!(arch.as_bytes(), b"aarch64") {
        ("otw-update-aarch64.json", "otw-update-aarch64.json.sig")
    } else {
        ("otw-update.json", "otw-update.json.sig")
    }
}

/// The manifest's asset name.
#[cfg(all(not(feature = "std"), target_arch = "aarch64"))]
pub const MANIFEST: &str = "otw-update-aarch64.json";
/// The manifest's asset name.
#[cfg(not(all(not(feature = "std"), target_arch = "aarch64")))]
pub const MANIFEST: &str = "otw-update.json";
/// Its signature's.
#[cfg(all(not(feature = "std"), target_arch = "aarch64"))]
pub const SIGNATURE: &str = "otw-update-aarch64.json.sig";
/// Its signature's.
#[cfg(not(all(not(feature = "std"), target_arch = "aarch64")))]
pub const SIGNATURE: &str = "otw-update.json.sig";

/// The parts OTW updates.
pub const KERNEL: &str = "kernel";
pub const APP_CENTER: &str = "app-center";

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn urls_of_the_latest_release_and_its_files() {
        let (manifest, signature) = manifest_urls(RELEASES);
        assert_eq!(manifest, "https://github.com/bkielbasa/otw/releases/latest/download/otw-update.json");
        assert_eq!(signature, "https://github.com/bkielbasa/otw/releases/latest/download/otw-update.json.sig");
        assert_eq!(file_url(RELEASES, "v0.2.0", "otw-kernel.efi"), "https://github.com/bkielbasa/otw/releases/download/v0.2.0/otw-kernel.efi");
        assert_eq!(manifest_for_arch("x86_64"), ("otw-update.json", "otw-update.json.sig"));
        assert_eq!(manifest_for_arch("aarch64"), ("otw-update-aarch64.json", "otw-update-aarch64.json.sig"));
    }

    #[test]
    fn the_release_key_is_built_in() {
        // Tests are not built with a test key: the release key is used.
        if option_env!("OTW_UPDATE_KEY").is_none() {
            assert_eq!(sha256::hex(&release_key()), RELEASE_KEY_HEX);
            assert_eq!(base_url(), RELEASES);
        }
        assert!(version::Version::parse(VERSION).is_some());
    }
}
