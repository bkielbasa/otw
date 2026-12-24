//! Checking a FAT32 volume the way `fsck.fat -n` does, without changing
//! it: the FAT copies agree, FSInfo's free count is right (or unknown),
//! the backup boot sector matches, every file's and directory's cluster
//! chain is whole and no cluster is in two of them, and no cluster is
//! marked used that nothing reaches. Used to prove a volume grown (`otw-disk
//! grow`) or written is sound.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{format, string::String, vec, vec::Vec};

use super::{Fat32Error, Fat32FileSystem};

/// What a check found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckReport {
    /// What is wrong, one line each (empty: nothing).
    pub problems: Vec<String>,
    pub files: usize,
    pub directories: usize,
    /// Clusters the files and directories use.
    pub used_clusters: u32,
    pub free_clusters: u32,
    /// Clusters marked used that no file or directory reaches (what a
    /// write cut off part-way leaves: harmless, but space lost).
    pub lost_clusters: u32,
}

impl CheckReport {
    /// Nothing wrong and nothing lost.
    pub fn clean(&self) -> bool {
        self.problems.is_empty() && self.lost_clusters == 0
    }

    /// One line for the log.
    pub fn summary(&self, drive: &str) -> String {
        format!(
            "{drive} {} files, {} folders; {} clusters used, {} free, {} lost; {} problems",
            self.files,
            self.directories,
            self.used_clusters,
            self.free_clusters,
            self.lost_clusters,
            self.problems.len()
        )
    }

    /// What to tell the user after the check at a start that followed an
    /// unclean shutdown (#28): nothing when nothing is wrong (lost
    /// clusters, a write cut off, are only space), else the problems, the
    /// first few of them.
    pub fn notice(&self, drive: &str) -> Option<String> {
        if self.problems.is_empty() {
            return None;
        }
        const SHOWN: usize = 5;
        let mut text = format!(
            "{drive} was not shut down properly, and a check of it found {} problem{}:\n",
            self.problems.len(),
            if self.problems.len() == 1 { "" } else { "s" }
        );
        for problem in self.problems.iter().take(SHOWN) {
            text.push_str(&format!("\n- {problem}"));
        }
        if self.problems.len() > SHOWN {
            text.push_str(&format!("\n- and {} more (in the log)", self.problems.len() - SHOWN));
        }
        text.push_str("\n\nCopy the files you need from it, and run a disk repair tool on it.");
        Some(text)
    }
}

impl Fat32FileSystem {
    /// The first FAT, every entry (masked to 28 bits).
    pub(super) fn fat_entries(&self) -> Result<Vec<u32>, Fat32Error> {
        self.fat_copy(0).map(|raw| raw.chunks_exact(4).map(|e| u32::from_le_bytes(e.try_into().unwrap()) & 0x0FFF_FFFF).collect())
    }

    /// FAT copy `index`, its first `cluster_count + 2` entries as bytes.
    fn fat_copy(&self, index: u32) -> Result<Vec<u8>, Fat32Error> {
        let sector = self.bytes_per_sector as u64;
        let at = (self.reserved_sectors as u64 + index as u64 * self.fat_sectors as u64) * sector;
        let mut raw = vec![0u8; (self.cluster_count as usize + 2) * 4];
        self.volume.read_at(at, &mut raw)?;
        Ok(raw)
    }

    /// How many clusters are free (counted in the FAT).
    pub fn free_cluster_count(&self) -> Result<u32, Fat32Error> {
        Ok(self.fat_entries()?[2..].iter().filter(|&&e| e == 0).count() as u32)
    }

    /// The bytes in a cluster.
    pub fn cluster_size(&self) -> u32 {
        self.bytes_per_sector * self.sectors_per_cluster
    }

    /// Check the volume (it is not changed).
    pub fn check(&self) -> Result<CheckReport, Fat32Error> {
        let mut report = CheckReport::default();
        let problems = &mut report.problems;
        let fat = self.fat_entries()?;
        let first_copy = self.fat_copy(0)?;
        for copy in 1..self.fat_count {
            let other = self.fat_copy(copy)?;
            if let Some(at) = first_copy.chunks_exact(4).zip(other.chunks_exact(4)).position(|(a, b)| a != b) {
                problems.push(format!("FAT copy {copy} differs from the first at cluster {at}"));
            }
        }
        let end = self.cluster_count + 2;
        report.free_clusters = fat[2..].iter().filter(|&&e| e == 0).count() as u32;
        for (cluster, &entry) in fat.iter().enumerate().skip(2) {
            if entry >= end && entry < 0x0FFF_FFF7 || entry == 1 {
                problems.push(format!("cluster {cluster} points outside the volume ({entry:#x})"));
            }
        }
        // The boot sector, its backup and FSInfo.
        let sector = self.bytes_per_sector as usize;
        let mut boot = vec![0u8; sector];
        self.volume.read_at(0, &mut boot)?;
        let backup = u16::from_le_bytes([boot[50], boot[51]]) as u32;
        if backup != 0 && backup < self.reserved_sectors {
            let mut copy = vec![0u8; sector];
            self.volume.read_at(backup as u64 * sector as u64, &mut copy)?;
            if copy[..90] != boot[..90] {
                problems.push(String::from("the backup boot sector differs from the boot sector"));
            }
        }
        if self.fsinfo_sector != 0 {
            let mut info = vec![0u8; sector];
            self.volume.read_at(self.fsinfo_sector as u64 * sector as u64, &mut info)?;
            let word = |at: usize| u32::from_le_bytes(info[at..at + 4].try_into().unwrap());
            if word(0) != 0x41615252 || word(484) != 0x61417272 {
                problems.push(String::from("FSInfo has no signature"));
            } else {
                let free = word(488);
                if free != u32::MAX && free != report.free_clusters {
                    problems.push(format!("FSInfo says {free} clusters are free, the FAT {}", report.free_clusters));
                }
                let next = word(492);
                if next != u32::MAX && (next < 2 || next >= end) {
                    problems.push(format!("FSInfo's next free cluster {next} is outside the volume"));
                }
            }
        }
        // The tree, from the root: each cluster in one chain at most.
        let mut owner = vec![false; end as usize];
        let cluster_bytes = self.cluster_size() as u64;
        let mut follow = |first: u32, path: &str, problems: &mut Vec<String>| -> u32 {
            let mut length = 0;
            let mut cluster = first;
            loop {
                if cluster < 2 || cluster >= end {
                    problems.push(format!("{path}: its chain reaches cluster {cluster:#x}, outside the volume"));
                    return length;
                }
                if owner[cluster as usize] {
                    problems.push(format!("{path}: cluster {cluster} is in another chain too"));
                    return length;
                }
                owner[cluster as usize] = true;
                length += 1;
                match fat[cluster as usize] {
                    0 => {
                        problems.push(format!("{path}: its chain reaches free cluster {cluster}"));
                        return length;
                    }
                    next if next >= 0x0FFF_FFF8 => return length,
                    next => cluster = next,
                }
            }
        };
        let mut beyond_ends = 0u32;
        let root_length = follow(self.root_cluster, "/", problems);
        report.used_clusters += root_length;
        let mut stack = vec![(self.root_cluster, String::new(), 0u32)];
        while let Some((directory, path, parent)) = stack.pop() {
            report.directories += 1;
            let entries = match self.read_directory_from_volume(directory) {
                Ok(entries) => entries,
                Err(error) => {
                    problems.push(format!("{path}/: {error}"));
                    continue;
                }
            };
            for (entry, _) in entries {
                if entry.name == "." || entry.name == ".." {
                    let expected = if entry.name == "." { directory } else { parent };
                    if directory != self.root_cluster && entry.cluster != expected {
                        problems.push(format!("{path}/{}: points at cluster {}, not {expected}", entry.name, entry.cluster));
                    }
                    continue;
                }
                let at = format!("{path}/{}", entry.name);
                if entry.is_directory() {
                    if entry.cluster < 2 {
                        problems.push(format!("{at}: a directory without clusters"));
                        continue;
                    }
                    report.used_clusters += follow(entry.cluster, &at, problems);
                    let parent_number = if directory == self.root_cluster { 0 } else { directory };
                    stack.push((entry.cluster, at, parent_number));
                } else {
                    report.files += 1;
                    let needed = (entry.size as u64).div_ceil(cluster_bytes) as u32;
                    if entry.cluster == 0 {
                        if needed != 0 {
                            problems.push(format!("{at}: {} bytes but no clusters", entry.size));
                        }
                        continue;
                    }
                    let length = follow(entry.cluster, &at, problems);
                    if length < needed.max(1) {
                        problems.push(format!("{at}: {} bytes in {length} clusters, not {}", entry.size, needed.max(1)));
                    }
                    // Longer than it needs: a file growing in place cut
                    // off before its entry said so (#1806); the rest is
                    // space lost (`free_lost_clusters` gives it back).
                    let beyond = length.saturating_sub(needed.max(1));
                    report.used_clusters += length - beyond;
                    beyond_ends += beyond;
                }
            }
        }
        report.lost_clusters = (2..end).filter(|&c| fat[c as usize] != 0 && !owner[c as usize]).count() as u32 + beyond_ends;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::CheckReport;

    #[test]
    fn the_user_is_told_only_of_real_problems_after_an_unclean_shutdown() {
        let fine = CheckReport { files: 3, lost_clusters: 2, ..CheckReport::default() };
        assert_eq!(fine.notice("C:"), None, "lost clusters are only space");
        assert_eq!(fine.summary("C:"), "C: 3 files, 0 folders; 0 clusters used, 0 free, 2 lost; 0 problems");
        let one = CheckReport { problems: vec![String::from("/A.TXT: cluster 9 is in another chain too")], ..CheckReport::default() };
        let text = one.notice("C:").unwrap();
        assert!(text.starts_with("C: was not shut down properly, and a check of it found 1 problem:\n\n- /A.TXT: cluster 9"), "{text}");
        let many = CheckReport { problems: (0..8).map(|i| format!("problem {i}")).collect(), ..CheckReport::default() };
        let text = many.notice("C:").unwrap();
        assert!(text.contains("found 8 problems") && text.contains("- problem 4") && !text.contains("- problem 5"), "{text}");
        assert!(text.contains("- and 3 more (in the log)"), "{text}");
    }
}
