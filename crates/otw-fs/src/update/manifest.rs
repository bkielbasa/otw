//! The update manifest, `otw-update.json`, attached to each release with
//! its Ed25519 signature (`otw-update.json.sig`, the 64 bytes of the
//! signature of the manifest's exact bytes):
//!
//! ```json
//! {
//!   "format": 1,
//!   "release": "v0.2.0",
//!   "published": "2026-12-01T10:00:00Z",
//!   "notes": "What is new, in a few lines.",
//!   "notes_url": "https://github.com/bkielbasa/otw/releases/tag/v0.2.0",
//!   "parts": [
//!     {"id": "kernel", "name": "OTW", "version": "0.2.0",
//!      "files": [{"name": "otw-kernel.efi", "size": 5506048, "sha256": "…"}]},
//!     {"id": "app-center", "name": "App Center", "version": "0.2.0",
//!      "files": [{"name": "app-center.exe", "size": 1234, "sha256": "…"}, …]}
//!   ]
//! }
//! ```
//!
//! Each file is a release asset of that name. Nothing in a manifest is
//! used before its signature checks against OTW's release key.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::json::{self, Value};
use super::sha256;
use super::version::Version;

/// The manifest format this OTW reads.
pub const FORMAT: u64 = 1;
/// The largest file a part may have.
pub const MAX_FILE: u64 = 64 << 20;
/// The longest release notes kept.
const MAX_NOTES: usize = 4000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// The release's tag ("v0.2.0").
    pub release: String,
    pub published: String,
    /// What is new, briefly.
    pub notes: String,
    /// Where the release notes are in full.
    pub notes_url: String,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// "kernel", "app-center".
    pub id: String,
    /// What people call it.
    pub name: String,
    pub version: String,
    pub files: Vec<File>,
}

impl Part {
    /// All its files' bytes together.
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// The release asset's name.
    pub name: String,
    /// The file's name when installed (`"as"` in the manifest), when the
    /// release asset is named for its architecture (e.g.
    /// `app-center-aarch64.exe` installed as `app-center.exe`).
    pub install_as: Option<String>,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl File {
    /// The file's name when installed.
    pub fn install_name(&self) -> &str {
        self.install_as.as_deref().unwrap_or(&self.name)
    }

    /// Whether `bytes` are this file: its size and SHA-256.
    pub fn check(&self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() as u64 != self.size {
            return Err(format!("{} has {} bytes, not the {} the release says", self.name, bytes.len(), self.size));
        }
        if sha256::digest(bytes) != self.sha256 {
            return Err(format!("{} is not the file the release has (its SHA-256 differs)", self.name));
        }
        Ok(())
    }
}

/// A name that is safe as a file name and in a URL path.
pub fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value.get(key).and_then(Value::as_str).ok_or_else(|| format!("no \"{key}\""))
}

/// Read a manifest (its signature already checked: see [`verify`]).
pub fn parse(bytes: &[u8]) -> Result<Manifest, String> {
    let text_of = core::str::from_utf8(bytes).map_err(|_| String::from("the manifest is not UTF-8"))?;
    let root = json::parse(text_of)?;
    match root.get("format").and_then(Value::as_u64) {
        Some(FORMAT) => {}
        Some(other) => return Err(format!("manifest format {other} is newer than this OTW reads")),
        None => return Err(String::from("no \"format\"")),
    }
    let release = text(&root, "release")?.to_string();
    if !safe_name(&release) {
        return Err(format!("bad release name {release:?}"));
    }
    let mut notes: String = root.get("notes").and_then(Value::as_str).unwrap_or("").to_string();
    if notes.len() > MAX_NOTES {
        let mut cut = MAX_NOTES;
        while !notes.is_char_boundary(cut) {
            cut -= 1;
        }
        notes.truncate(cut);
    }
    let mut parts = Vec::new();
    for part in root.get("parts").and_then(Value::as_array).ok_or("no \"parts\"")? {
        let id = text(part, "id")?.to_string();
        let version = text(part, "version")?.to_string();
        if Version::parse(&version).is_none() || !super::version::safe_version(&version) {
            return Err(format!("part {id}: bad version {version:?}"));
        }
        let mut files = Vec::new();
        for file in part.get("files").and_then(Value::as_array).ok_or_else(|| format!("part {id}: no \"files\""))? {
            let name = text(file, "name")?.to_string();
            if !safe_name(&name) {
                return Err(format!("part {id}: bad file name {name:?}"));
            }
            let install_as = match file.get("as").and_then(Value::as_str) {
                Some(target) => {
                    if !safe_name(target) {
                        return Err(format!("part {id}: bad target file name {target:?}"));
                    }
                    Some(target.to_string())
                }
                None => None,
            };
            let size = file.get("size").and_then(Value::as_u64).ok_or_else(|| format!("{name}: no \"size\""))?;
            if size > MAX_FILE {
                return Err(format!("{name}: too big ({size} bytes)"));
            }
            let sha256 = sha256::from_hex::<32>(text(file, "sha256")?).ok_or_else(|| format!("{name}: bad \"sha256\""))?;
            files.push(File { name, install_as, size, sha256 });
        }
        if files.is_empty() {
            return Err(format!("part {id} has no files"));
        }
        let mut installed_names: Vec<&str> = files.iter().map(File::install_name).collect();
        installed_names.sort_unstable();
        if installed_names.windows(2).any(|w| w[0].eq_ignore_ascii_case(w[1])) {
            return Err(format!("part {id}: two files installed under one name"));
        }
        let name = part.get("name").and_then(Value::as_str).unwrap_or(&id).to_string();
        parts.push(Part { id, name, version, files });
    }
    // No two files of the release with one name.
    let mut names: Vec<&str> = parts.iter().flat_map(|p| p.files.iter().map(|f| f.name.as_str())).collect();
    names.sort_unstable();
    if names.windows(2).any(|w| w[0].eq_ignore_ascii_case(w[1])) {
        return Err(String::from("two files with one name"));
    }
    Ok(Manifest {
        release,
        published: root.get("published").and_then(Value::as_str).unwrap_or("").to_string(),
        notes,
        notes_url: root.get("notes_url").and_then(Value::as_str).unwrap_or("").to_string(),
        parts,
    })
}

/// Why a manifest was not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The signature is not OTW's release key's signature of these bytes.
    Signature,
    /// Signed, but not a manifest this OTW reads.
    Malformed(String),
}

impl core::fmt::Display for Refused {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Signature => f.write_str("the update's signature is not valid: it was not made by OTW's release key"),
            Self::Malformed(why) => write!(f, "the update's manifest cannot be read: {why}"),
        }
    }
}

/// Whether `signature` (64 bytes) is `key`'s Ed25519 signature of
/// `message`.
pub fn signature_valid(message: &[u8], signature: &[u8], key: &[u8; 32]) -> bool {
    let Ok(signature) = ed25519_compact::Signature::from_slice(signature) else {
        return false;
    };
    let Ok(key) = ed25519_compact::PublicKey::from_slice(key) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

/// The manifest in `bytes`, once `signature` checks against `key`.
pub fn verify(bytes: &[u8], signature: &[u8], key: &[u8; 32]) -> Result<Manifest, Refused> {
    if !signature_valid(bytes, signature, key) {
        return Err(Refused::Signature);
    }
    parse(bytes).map_err(Refused::Malformed)
}

/// Signed test manifests, for the tests here and above (the shell's updates).
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A key pair for tests (seed 1, 2, 3...).
    pub fn test_keys() -> ed25519_compact::KeyPair {
        let seed: [u8; 32] = core::array::from_fn(|i| i as u8 + 1);
        ed25519_compact::KeyPair::from_seed(ed25519_compact::Seed::new(seed))
    }

    pub fn sign(bytes: &[u8]) -> Vec<u8> {
        test_keys().sk.sign(bytes, None).to_vec()
    }

    pub fn public() -> [u8; 32] {
        *test_keys().pk
    }

    /// Another key pair (a second repository's, #1769: seed 101, 102...).
    pub fn other_keys() -> ed25519_compact::KeyPair {
        let seed: [u8; 32] = core::array::from_fn(|i| i as u8 + 101);
        ed25519_compact::KeyPair::from_seed(ed25519_compact::Seed::new(seed))
    }

    pub fn sign_other(bytes: &[u8]) -> Vec<u8> {
        other_keys().sk.sign(bytes, None).to_vec()
    }

    pub fn public_other() -> [u8; 32] {
        *other_keys().pk
    }

    /// A manifest's text with these parts: (id, version, [(file, bytes)]).
    pub fn manifest_text(release: &str, parts: &[(&str, &str, &[(&str, &[u8])])]) -> String {
        let parts: Vec<String> = parts
            .iter()
            .map(|(id, version, files)| {
                let files: Vec<String> = files
                    .iter()
                    .map(|(name, bytes)| format!("{{\"name\": \"{name}\", \"size\": {}, \"sha256\": \"{}\"}}", bytes.len(), sha256::hex(&sha256::digest(bytes))))
                    .collect();
                format!("{{\"id\": \"{id}\", \"name\": \"{id}\", \"version\": \"{version}\", \"files\": [{}]}}", files.join(", "))
            })
            .collect();
        format!(
            "{{\"format\": 1, \"release\": \"{release}\", \"published\": \"2026-12-01T10:00:00Z\", \"notes\": \"Faster.\\nSmaller.\", \"notes_url\": \"https://example.test/{release}\", \"parts\": [{}]}}",
            parts.join(", ")
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    pub use super::testing::*;

    #[test]
    fn a_signed_manifest_is_read() {
        let text = manifest_text("v0.2.0", &[("kernel", "0.2.0", &[("otw-kernel.efi", b"kernel")]), ("app-center", "0.2.0", &[("app-center.exe", b"ac"), ("libunwind.dll", b"u")])]);
        let manifest = verify(text.as_bytes(), &sign(text.as_bytes()), &public()).unwrap();
        assert_eq!(manifest.release, "v0.2.0");
        assert_eq!(manifest.notes, "Faster.\nSmaller.");
        assert_eq!(manifest.notes_url, "https://example.test/v0.2.0");
        assert_eq!(manifest.parts.len(), 2);
        let ac = &manifest.parts[1];
        assert_eq!((ac.id.as_str(), ac.version.as_str(), ac.size()), ("app-center", "0.2.0", 3));
        assert!(ac.files[0].check(b"ac").is_ok());
    }

    #[test]
    fn a_development_builds_version_is_read() {
        // Issue #1088: "+dev.15.gabc1234" is SemVer build metadata.
        let text = manifest_text("v0.4.0-dev.15", &[("kernel", "0.4.0+dev.15.gabc1234", &[("otw-kernel.efi", b"kernel")])]);
        let manifest = verify(text.as_bytes(), &sign(text.as_bytes()), &public()).unwrap();
        assert_eq!(manifest.parts[0].version, "0.4.0+dev.15.gabc1234");
    }

    #[test]
    fn a_bad_signature_or_changed_byte_is_refused() {
        let text = manifest_text("v0.2.0", &[("kernel", "0.2.0", &[("otw-kernel.efi", b"kernel")])]);
        let signature = sign(text.as_bytes());
        // One byte of the manifest changed.
        let mut changed = text.clone().into_bytes();
        let at = text.find("0.2.0\", \"files").unwrap();
        changed[at] = b'9';
        assert_eq!(verify(&changed, &signature, &public()), Err(Refused::Signature));
        // A signature by another key.
        let other = ed25519_compact::KeyPair::from_seed(ed25519_compact::Seed::new([9; 32]));
        assert_eq!(verify(text.as_bytes(), other.sk.sign(text.as_bytes(), None).as_ref(), &public()), Err(Refused::Signature));
        // A mangled signature.
        let mut bad = signature.clone();
        bad[10] ^= 1;
        assert_eq!(verify(text.as_bytes(), &bad, &public()), Err(Refused::Signature));
        assert_eq!(verify(text.as_bytes(), &signature[..63], &public()), Err(Refused::Signature));
        assert_eq!(verify(text.as_bytes(), b"", &public()), Err(Refused::Signature));
    }

    #[test]
    fn a_tampered_file_fails_its_check() {
        let file = File { name: "app-center.exe".into(), install_as: None, size: 5, sha256: sha256::digest(b"right") };
        assert_eq!(file.install_name(), "app-center.exe");
        assert!(file.check(b"right").is_ok());
        assert!(file.check(b"wrong").unwrap_err().contains("SHA-256"));
        assert!(file.check(b"short").is_err());
        assert!(file.check(b"longer").unwrap_err().contains("bytes"));
    }

    #[test]
    fn an_arch_suffixed_asset_installs_under_its_target_name_and_validates_it() {
        let sha = sha256::hex(&sha256::digest(b"arm64"));
        let good = format!(
            "{{\"format\": 1, \"release\": \"v0.2.0\", \"parts\": [{{\"id\": \"app-center\", \"name\": \"App Center\", \"version\": \"0.2.0\", \"files\": [{{\"name\": \"app-center-aarch64.exe\", \"as\": \"app-center.exe\", \"size\": 5, \"sha256\": \"{sha}\"}}]}}]}}"
        );
        let parsed = verify(good.as_bytes(), &sign(good.as_bytes()), &public()).unwrap();
        let file = &parsed.parts[0].files[0];
        assert_eq!(file.name, "app-center-aarch64.exe");
        assert_eq!(file.install_name(), "app-center.exe");

        let bad_target = good.replace("\"as\": \"app-center.exe\"", "\"as\": \"../app-center.exe\"");
        assert!(matches!(verify(bad_target.as_bytes(), &sign(bad_target.as_bytes()), &public()), Err(Refused::Malformed(_))));

        let dup_target = format!(
            "{{\"format\": 1, \"release\": \"v0.2.0\", \"parts\": [{{\"id\": \"app-center\", \"name\": \"App Center\", \"version\": \"0.2.0\", \"files\": [{{\"name\": \"a.exe\", \"as\": \"app-center.exe\", \"size\": 5, \"sha256\": \"{sha}\"}}, {{\"name\": \"b.exe\", \"as\": \"APP-CENTER.EXE\", \"size\": 5, \"sha256\": \"{sha}\"}}]}}]}}"
        );
        assert!(matches!(verify(dup_target.as_bytes(), &sign(dup_target.as_bytes()), &public()), Err(Refused::Malformed(_))));
    }

    #[test]
    fn unsafe_or_odd_manifests_are_refused_even_when_signed() {
        let cases = [
            manifest_text("v0.2.0", &[("kernel", "0.2.0", &[("../BOOTX64.EFI", b"k")])]),
            manifest_text("v0.2.0", &[("kernel", "0.2.0", &[("a\\\\b.efi", b"k")])]),
            manifest_text("v0.2.0", &[("kernel", "0.2.0", &[(".hidden", b"k")])]),
            manifest_text("v0.2/0", &[("kernel", "0.2.0", &[("k.efi", b"k")])]),
            manifest_text("v0.2.0", &[("kernel", "latest", &[("k.efi", b"k")])]),
            // A version is written into the boot partition's marker: no
            // line breaks, field or path separators, nothing too long
            // (issue #1088).
            manifest_text("v0.2.0", &[("kernel", "0.2.0+a b", &[("k.efi", b"k")])]),
            manifest_text("v0.2.0", &[("kernel", "0.2.0+x/y", &[("k.efi", b"k")])]),
            manifest_text("v0.2.0", &[("kernel", "0.2.0+x=y", &[("k.efi", b"k")])]),
            manifest_text("v0.2.0", &[("kernel", "0.2.0+dev\\nsize=1", &[("k.efi", b"k")])]),
            manifest_text("v0.2.0", &[("kernel", &format!("0.2.0+{}", "9".repeat(60)), &[("k.efi", b"k")])]),
            manifest_text("v0.2.0", &[("kernel", "0.2.0", &[])]),
            manifest_text("v0.2.0", &[("kernel", "0.2.0", &[("k.efi", b"k")]), ("app-center", "0.2.0", &[("K.EFI", b"k")])]),
            manifest_text("v0.2.0", &[("kernel", "0.2.0", &[("k.efi", b"k")])]).replace("\"format\": 1", "\"format\": 2"),
            manifest_text("v0.2.0", &[("kernel", "0.2.0", &[("k.efi", b"k")])]).replace("\"size\": 1", "\"size\": 99999999999"),
            String::from("not json"),
        ];
        for text in cases {
            let result = verify(text.as_bytes(), &sign(text.as_bytes()), &public());
            assert!(matches!(result, Err(Refused::Malformed(_))), "{text}: {result:?}");
        }
    }

    #[test]
    fn safe_names() {
        for good in ["otw-kernel.efi", "app-center.exe", "libunwind.dll", "v0.1.0", "a_b"] {
            assert!(safe_name(good), "{good}");
        }
        for bad in ["", ".", "..", "a/b", "a\\b", "a b", "c:x", &"x".repeat(65)] {
            assert!(!safe_name(bad), "{bad}");
        }
    }
}
