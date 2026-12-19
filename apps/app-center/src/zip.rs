//! A minimal ZIP reader, enough to take `Public/index.db` out of the
//! winget `source2.msix` package (an MSIX package is a ZIP64 archive).
//! Supports stored and deflated entries and ZIP64 sizes and offsets.
//! Also unpacks zip installers (a nested installer or portable programs)
//! into a folder ([`Archive::extract_to`]).

use crate::error::{Error, Result};

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    method: u16,
    compressed_size: u64,
    size: u64,
    local_offset: u64,
}

pub struct Archive<'a> {
    data: &'a [u8],
    entries: Vec<Entry>,
}

fn le16(b: &[u8], off: usize) -> Result<u16> {
    b.get(off..off + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| Error::format("truncated ZIP archive"))
}

fn le32(b: &[u8], off: usize) -> Result<u32> {
    b.get(off..off + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| Error::format("truncated ZIP archive"))
}

fn le64(b: &[u8], off: usize) -> Result<u64> {
    b.get(off..off + 8)
        .map(|s| u64::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| Error::format("truncated ZIP archive"))
}

const EOCD: u32 = 0x0605_4b50;
const EOCD64: u32 = 0x0606_4b50;
const EOCD64_LOCATOR: u32 = 0x0706_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;

impl<'a> Archive<'a> {
    pub fn open(data: &'a [u8]) -> Result<Archive<'a>> {
        // The end of central directory record is 22 bytes plus a comment of
        // up to 64 KiB, so search backwards from the end.
        let lowest = data.len().saturating_sub(22 + 65535);
        let eocd = (lowest..=data.len().saturating_sub(22))
            .rev()
            .find(|&i| le32(data, i).ok() == Some(EOCD))
            .ok_or_else(|| Error::format("not a ZIP archive"))?;

        let mut count = le16(data, eocd + 10)? as u64;
        let mut cd_offset = le32(data, eocd + 16)? as u64;
        if count == 0xffff || cd_offset == 0xffff_ffff {
            // ZIP64: the locator sits right before the end record.
            let loc = eocd
                .checked_sub(20)
                .filter(|&l| le32(data, l).ok() == Some(EOCD64_LOCATOR))
                .ok_or_else(|| Error::format("missing ZIP64 locator"))?;
            let rec = le64(data, loc + 8)? as usize;
            if le32(data, rec)? != EOCD64 {
                return Err(Error::format("bad ZIP64 end record"));
            }
            count = le64(data, rec + 32)?;
            cd_offset = le64(data, rec + 48)?;
        }

        let mut entries = Vec::new();
        let mut pos = usize::try_from(cd_offset).map_err(|_| Error::format("bad ZIP offset"))?;
        for _ in 0..count {
            if le32(data, pos)? != CENTRAL {
                return Err(Error::format("bad ZIP central directory"));
            }
            let method = le16(data, pos + 10)?;
            let mut compressed_size = le32(data, pos + 20)? as u64;
            let mut size = le32(data, pos + 24)? as u64;
            let name_len = le16(data, pos + 28)? as usize;
            let extra_len = le16(data, pos + 30)? as usize;
            let comment_len = le16(data, pos + 32)? as usize;
            let mut local_offset = le32(data, pos + 42)? as u64;
            let name_bytes = data
                .get(pos + 46..pos + 46 + name_len)
                .ok_or_else(|| Error::format("truncated ZIP archive"))?;
            let name = String::from_utf8_lossy(name_bytes).into_owned();

            // A ZIP64 extra field holds the real values of the fields that
            // are 0xffffffff, in this order.
            let mut extra = pos + 46 + name_len;
            let extra_end = extra + extra_len;
            while extra + 4 <= extra_end {
                let id = le16(data, extra)?;
                let len = le16(data, extra + 2)? as usize;
                if id == 0x0001 {
                    let mut f = extra + 4;
                    for field in [&mut size, &mut compressed_size, &mut local_offset] {
                        if *field == 0xffff_ffff && f + 8 <= extra + 4 + len {
                            *field = le64(data, f)?;
                            f += 8;
                        }
                    }
                }
                extra += 4 + len;
            }

            entries.push(Entry {
                name,
                method,
                compressed_size,
                size,
                local_offset,
            });
            pos = extra_end + comment_len;
        }
        Ok(Archive { data, entries })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The uncompressed contents of the entry called `name`. MSIX packages
    /// percent-encode some characters in names, so a name matches in either form.
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.name == name || crate::util::percent_decode(&e.name) == name)
            .ok_or_else(|| Error::format(format!("{name} is not in the archive")))?;
        let off =
            usize::try_from(entry.local_offset).map_err(|_| Error::format("bad ZIP offset"))?;
        if le32(self.data, off)? != LOCAL {
            return Err(Error::format("bad ZIP local header"));
        }
        let start =
            off + 30 + le16(self.data, off + 26)? as usize + le16(self.data, off + 28)? as usize;
        let raw = usize::try_from(entry.compressed_size)
            .ok()
            .and_then(|len| self.data.get(start..start.checked_add(len)?))
            .ok_or_else(|| Error::format("truncated ZIP entry"))?;
        let out = match entry.method {
            0 => raw.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec(raw)
                .map_err(|e| Error::format(format!("bad deflate data in {name}: {e:?}")))?,
            m => {
                return Err(Error::format(format!(
                    "unsupported ZIP method {m} for {name}"
                )))
            }
        };
        if out.len() as u64 != entry.size {
            return Err(Error::format(format!("{name} has the wrong size")));
        }
        Ok(out)
    }
}

/// The parts of an entry's name as a relative path, or None when it would
/// leave the folder it is unpacked into (an absolute path, a drive, `..`)
/// or names nothing. Either slash separates.
pub fn safe_relative(name: &str) -> Option<Vec<&str>> {
    if name.starts_with(['/', '\\']) {
        return None;
    }
    let parts: Vec<&str> = name
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    let bad = |p: &&str| {
        *p == ".." || p.contains(':') || p.chars().any(|c| c.is_control() || "<>\"|?*".contains(c))
    };
    if parts.is_empty() || parts.iter().any(bad) {
        return None;
    }
    Some(parts)
}

impl Archive<'_> {
    /// Unpacks every entry into `dir` (made if needed), keeping the
    /// archive's folders; the files written, relative to `dir`. An entry
    /// whose name would leave `dir` is an error, and nothing after it is
    /// written.
    pub fn extract_to(&self, dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>> {
        std::fs::create_dir_all(dir)?;
        let mut out = Vec::new();
        for entry in &self.entries {
            let parts = safe_relative(&entry.name).ok_or_else(|| {
                Error::format(format!(
                    "{:?} would be unpacked outside its folder",
                    entry.name
                ))
            })?;
            let relative: std::path::PathBuf = parts.iter().collect();
            let path = dir.join(&relative);
            if entry.name.ends_with(['/', '\\']) {
                std::fs::create_dir_all(&path)?;
                continue;
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, self.read(&entry.name)?)?;
            out.push(relative);
        }
        Ok(out)
    }
}

/// A ZIP archive of `files` (name, contents), deflated, for tests.
#[cfg(test)]
pub(crate) fn build(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let packed = miniz_oxide::deflate::compress_to_vec(data, 6);
        let offset = out.len() as u32;
        let header = |sig: u32, central: bool| {
            let mut h = sig.to_le_bytes().to_vec();
            if central {
                h.extend(20u16.to_le_bytes()); // made by
            }
            h.extend(20u16.to_le_bytes()); // needed
            h.extend(0u16.to_le_bytes()); // flags
            h.extend(8u16.to_le_bytes()); // deflate
            h.extend(0u32.to_le_bytes()); // time, date
            h.extend(0u32.to_le_bytes()); // crc (not checked)
            h.extend((packed.len() as u32).to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend(0u16.to_le_bytes()); // extra
            if central {
                h.extend([0u8; 6]); // comment, disk, internal attributes
                h.extend(0u32.to_le_bytes()); // external attributes
                h.extend(offset.to_le_bytes());
            }
            h.extend(name.as_bytes());
            h
        };
        out.extend(header(LOCAL, false));
        out.extend(&packed);
        central.extend(header(CENTRAL, true));
    }
    let cd_offset = out.len() as u32;
    out.extend(&central);
    out.extend(EOCD.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(cd_offset.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/sample.zip"
        ))
        .unwrap()
    }

    #[test]
    fn lists_entries() {
        let data = fixture();
        let zip = Archive::open(&data).unwrap();
        let names: Vec<&str> = zip.entries().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Public/index.db", "AppxManifest.xml"]);
    }

    #[test]
    fn reads_deflated_and_stored_entries() {
        let data = fixture();
        let zip = Archive::open(&data).unwrap();
        assert_eq!(
            zip.read("Public/index.db").unwrap(),
            b"pretend database ".repeat(200)
        );
        assert_eq!(zip.read("AppxManifest.xml").unwrap(), b"<Package/>");
        assert!(zip.read("missing").is_err());
    }

    #[test]
    fn rejects_garbage() {
        assert!(Archive::open(b"definitely not a zip file at all, no").is_err());
        let data = fixture();
        assert!(Archive::open(&data[..data.len() - 30]).is_err());
    }

    #[test]
    fn unpacks_into_a_folder_and_keeps_its_folders() {
        let data = build(&[
            ("app-2.0/app.exe", b"MZ app 2.0"),
            ("app-2.0/doc/", b""),
            ("app-2.0\\README.md", b"read me"),
        ]);
        let dir = crate::source::tests::temp_dir("zip-extract");
        let files = Archive::open(&data)
            .unwrap()
            .extract_to(&dir.join("out"))
            .unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(
            std::fs::read(dir.join("out/app-2.0/app.exe")).unwrap(),
            b"MZ app 2.0"
        );
        assert_eq!(
            std::fs::read(dir.join("out/app-2.0/README.md")).unwrap(),
            b"read me"
        );
        assert!(dir.join("out/app-2.0/doc").is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        for bad in [
            "../x.exe",
            "a/../../x",
            "/etc/x",
            "\\x",
            "C:\\x.exe",
            "a/b:c",
            "",
            "./",
        ] {
            assert!(safe_relative(bad).is_none(), "{bad:?}");
        }
        assert_eq!(safe_relative("a\\b/./c.exe").unwrap(), ["a", "b", "c.exe"]);
        let data = build(&[("ok.txt", b"1"), ("../evil.exe", b"MZ")]);
        let dir = crate::source::tests::temp_dir("zip-slip");
        assert!(Archive::open(&data)
            .unwrap()
            .extract_to(&dir.join("out"))
            .is_err());
        assert!(!dir.join("evil.exe").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_truncated_archive_unpacks_nothing_wrong() {
        let data = build(&[("app.exe", &[7u8; 5000])]);
        // Cut in the middle of the entry's data: the directory is gone.
        assert!(Archive::open(&data[..data.len() / 2]).is_err());
        // Data cut short under an intact directory: the entry is refused.
        let mut short = data.clone();
        let cut = 40;
        short.drain(40..40 + cut);
        let dir = crate::source::tests::temp_dir("zip-short");
        let r = Archive::open(&short).and_then(|a| a.extract_to(&dir));
        assert!(r.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
