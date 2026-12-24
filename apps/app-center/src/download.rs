//! Downloading an installer and checking its SHA-256.
//!
//! The file is written as `<name>.part`, hashed while it streams, and only
//! renamed to its real name once the hash matches the manifest; on a
//! mismatch the partial file is deleted.

use crate::error::{Error, Result};
use crate::hash::{self, HashingWriter};
use crate::manifest::Installer;
use crate::source::Fetch;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq)]
pub struct Downloaded {
    pub path: PathBuf,
    pub sha256: String,
    pub size: u64,
}

/// Downloads `installer` into `dir`. `progress` is called with the bytes
/// so far and the total, when known.
pub fn download(
    fetch: &dyn Fetch,
    installer: &Installer,
    dir: &Path,
    fallback_name: &str,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Downloaded> {
    download_cancellable(fetch, installer, dir, fallback_name, progress, None)
}

/// [`download`] that stops with [`Error::Cancelled`], deleting the partial
/// file, once `cancel` is set.
pub fn download_cancellable(
    fetch: &dyn Fetch,
    installer: &Installer,
    dir: &Path,
    fallback_name: &str,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancel: Option<&AtomicBool>,
) -> Result<Downloaded> {
    let cancelled = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    let expected = hash::normalize(&installer.sha256).ok_or_else(|| {
        Error::format(format!(
            "the manifest has no valid InstallerSha256 for {}; refusing to download unverified",
            installer.url
        ))
    })?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join(installer.file_name(fallback_name));
    let mut part_name = path.file_name().unwrap_or_default().to_os_string();
    part_name.push(".part");
    let part = dir.join(part_name);

    let result = (|| {
        let response = fetch.open(&installer.url)?;
        let mut body = response.body;
        let mut out = HashingWriter::new(BufWriter::new(File::create(&part)?));
        let mut buf = vec![0u8; 64 * 1024];
        progress(0, response.length);
        loop {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let n = body
                .read(&mut buf)
                .map_err(|e| crate::source::read_error(&installer.url, e))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            if installer.size.is_some_and(|size| out.written() > size) {
                return Err(Error::Untrusted(format!(
                    "{} is larger than the {} bytes its signed index gives",
                    installer.url,
                    installer.size.unwrap_or(0)
                )));
            }
            progress(out.written(), response.length);
        }
        let size = out.written();
        let (writer, actual) = out.finish();
        writer
            .into_inner()
            .map_err(|e| e.into_error())?
            .sync_all()?;
        hash::verify(&installer.url, &expected, &actual)?;
        Ok((actual, size))
    })();

    match result {
        Ok((sha256, size)) => {
            std::fs::rename(&part, &path)?;
            Ok(Downloaded { path, sha256, size })
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::tests::{temp_dir, FakeFetch};

    fn setup(content: &[u8], sha: &str) -> (FakeFetch, Installer) {
        let mut fetch = FakeFetch::default();
        fetch.files.insert(
            "https://dl.test/files/setup-1.0.exe".into(),
            content.to_vec(),
        );
        let installer = Installer {
            url: "https://dl.test/files/setup-1.0.exe".into(),
            sha256: sha.into(),
            installer_type: "exe".into(),
            ..Default::default()
        };
        (fetch, installer)
    }

    #[test]
    fn verified_download_is_kept() {
        let dir = temp_dir("dl-ok");
        let content = b"MZ pretend installer".repeat(10_000);
        let (fetch, inst) = setup(&content, &hash::sha256_hex(&content).to_uppercase());
        let mut calls = Vec::new();
        let d = download(&fetch, &inst, &dir, "x.exe", &mut |n, t| calls.push((n, t))).unwrap();
        assert_eq!(d.path, dir.join("setup-1.0.exe"));
        assert_eq!(d.size, content.len() as u64);
        assert_eq!(std::fs::read(&d.path).unwrap(), content);
        assert_eq!(calls.first(), Some(&(0, Some(content.len() as u64))));
        assert_eq!(
            calls.last(),
            Some(&(content.len() as u64, Some(content.len() as u64)))
        );
        assert!(!dir.join("setup-1.0.exe.part").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelling_deletes_the_partial_file() {
        let dir = temp_dir("dl-cancel");
        let content = vec![1u8; 300_000];
        let (fetch, inst) = setup(&content, &hash::sha256_hex(&content));
        let cancel = AtomicBool::new(false);
        let mut calls = 0;
        let err = download_cancellable(
            &fetch,
            &inst,
            &dir,
            "x.exe",
            &mut |n, _| {
                calls += 1;
                if n > 0 {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
            Some(&cancel),
        )
        .unwrap_err();
        assert!(matches!(err, Error::Cancelled), "{err}");
        assert_eq!(calls, 2);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mismatch_deletes_the_file() {
        let dir = temp_dir("dl-bad");
        let (fetch, inst) = setup(b"tampered", &hash::sha256_hex(b"original"));
        let err = download(&fetch, &inst, &dir, "x.exe", &mut |_, _| {}).unwrap_err();
        assert!(matches!(err, Error::HashMismatch { .. }), "{err}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_hash_is_refused_before_downloading() {
        let dir = temp_dir("dl-nohash");
        let (fetch, inst) = setup(b"x", "");
        assert!(matches!(
            download(&fetch, &inst, &dir, "x.exe", &mut |_, _| {}),
            Err(Error::Format(_))
        ));
        assert!(fetch.requests.borrow().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn http_errors_leave_nothing_behind() {
        let dir = temp_dir("dl-404");
        let (mut fetch, inst) = setup(b"x", &hash::sha256_hex(b"x"));
        fetch.files.clear();
        assert!(matches!(
            download(&fetch, &inst, &dir, "x.exe", &mut |_, _| {}),
            Err(Error::NotFound(_))
        ));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
