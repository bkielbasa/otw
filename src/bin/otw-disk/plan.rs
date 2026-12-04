//! What a sync will take of a volume's free space, worked out before
//! anything is written (#125): an update that does not fit stops before it
//! starts, not part-way.
//!
//! The folders given are merged as the sync goes through them (a later
//! folder's file replaces an earlier one's only with `--replace`), then
//! compared with the volume: a file added takes its clusters; a file
//! replaced takes what it grows by (a replaced file never needs more, see
//! `Fat32FileSystem::write_file`); a folder made takes its clusters for its
//! entries; a folder there takes more clusters only for the entries that do
//! not fit after its last one. Files made smaller are not counted as giving
//! room: what is needed is never less than what the sync takes.

use std::collections::BTreeMap;
use std::path::Path;

use otw_vm::fat32::{slots_for_name, Fat32Entry, Fat32FileSystem};

/// The tree of the folders given.
#[derive(Debug)]
enum Node {
    File { size: u64, replace: bool },
    Folder(Tree),
}

/// By name in lower case: the name as spelled, and what it is.
type Tree = BTreeMap<String, (String, Node)>;

/// Add `host`'s tree to `tree` as a sync of it would go after the trees
/// added before.
fn merge(tree: &mut Tree, host: &Path, replace: bool) -> Result<(), String> {
    for entry in std::fs::read_dir(host).map_err(|e| format!("{}: {e}", host.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
        let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        let key = name.to_lowercase();
        if meta.is_dir() {
            match tree.entry(key).or_insert_with(|| (name.clone(), Node::Folder(Tree::new()))) {
                (_, Node::Folder(inside)) => merge(inside, &path, replace)?,
                _ => return Err(format!("{} is a folder here, a file in a folder before", path.display())),
            }
        } else if meta.is_file() {
            let file = Node::File { size: meta.len(), replace };
            match tree.get(&key) {
                Some((_, Node::Folder(_))) => return Err(format!("{} is a file here, a folder in a folder before", path.display())),
                Some(_) if !replace => {}
                _ => {
                    tree.insert(key, (name, file));
                }
            }
        }
    }
    Ok(())
}

/// What the sync takes and what there is, in clusters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub needed: u64,
    pub free: u64,
    pub cluster_size: u64,
}

impl Space {
    pub fn mib(clusters: u64, cluster_size: u64) -> f64 {
        (clusters * cluster_size) as f64 / (1 << 20) as f64
    }
}

/// The clusters a sync of `groups` (folders, each with whether files there
/// are replaced) to `fs` takes, and the clusters free.
pub fn space(fs: &Fat32FileSystem, groups: &[(Vec<String>, bool)]) -> Result<Space, String> {
    let mut tree = Tree::new();
    for (folders, replace) in groups {
        for folder in folders {
            merge(&mut tree, Path::new(folder), *replace)?;
        }
    }
    let root = fs.list("/").map_err(|e| e.to_string())?;
    let needed = needed(fs, "", Some(&root), &tree)?;
    let free = fs.free_cluster_count().map_err(|e| e.to_string())? as u64;
    Ok(Space { needed, free, cluster_size: fs.cluster_size() as u64 })
}

/// The clusters `tree` takes in folder `guest` (`on_disk`: its entries,
/// if it is there).
fn needed(fs: &Fat32FileSystem, guest: &str, on_disk: Option<&[Fat32Entry]>, tree: &Tree) -> Result<u64, String> {
    let cluster = fs.cluster_size() as u64;
    let clusters = |size: u64| size.div_ceil(cluster);
    let mut total = 0;
    let mut slots = 0u64;
    for (name, node) in tree.values() {
        let path = format!("{guest}/{name}");
        let there = on_disk.and_then(|entries| entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)));
        match (node, there) {
            (Node::Folder(_), Some(entry)) if !entry.is_directory() => return Err(format!("{path} is a file on the disk, a folder here")),
            (Node::File { .. }, Some(entry)) if entry.is_directory() => return Err(format!("{path} is a folder on the disk, a file here")),
            (Node::Folder(inside), Some(_)) => {
                let entries = fs.list(&path).map_err(|e| format!("{path}: {e}"))?;
                total += needed(fs, &path, Some(&entries), inside)?;
            }
            (Node::Folder(inside), None) => {
                slots += slots_for_name(name) as u64;
                total += needed(fs, &path, None, inside)?;
            }
            (Node::File { size, replace }, Some(entry)) => {
                if *replace {
                    total += clusters(*size).saturating_sub(clusters(entry.size as u64));
                }
            }
            (Node::File { size, .. }, None) => {
                slots += slots_for_name(name) as u64;
                total += clusters(*size);
            }
        }
    }
    let per_cluster = fs.slots_per_cluster() as u64;
    total += match on_disk {
        // A folder made: "." and ".." and its entries.
        None => (2 + slots).div_ceil(per_cluster),
        Some(_) => {
            let room = fs.free_slots_at_end(if guest.is_empty() { "/" } else { guest }).map_err(|e| format!("{guest}/: {e}"))? as u64;
            slots.saturating_sub(room).div_ceil(per_cluster)
        }
    };
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpt::tests::scratch;
    use crate::grow::tests::{drive_c, image};

    fn host(name: &str, files: &[(&str, usize)]) -> String {
        let root = scratch(name);
        std::fs::remove_dir_all(&root).ok();
        for (path, size) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![7u8; *size]).unwrap();
        }
        root.to_string_lossy().into_owned()
    }

    #[test]
    fn what_a_sync_takes_is_counted_before_it_starts() {
        let path = image("space.img", 8192, 1);
        let fs = drive_c(&path);
        fs.create_dir("/WINDOWS").unwrap();
        fs.create_dir("/WINDOWS/FONTS").unwrap();
        fs.write_file("/WINDOWS/FONTS/LiberationMono-Bold.ttf", &[1; 3000]).unwrap();
        fs.write_file("/WINDOWS/FONTS/shrinks.ttf", &[1; 3000]).unwrap();
        let free = fs.free_cluster_count().unwrap() as u64;
        let extra = host(
            "space-extra",
            &[
                // Replaced: grows by 2 clusters; one that shrinks counts nothing.
                ("WINDOWS/FONTS/LiberationMono-Bold.ttf", 4000),
                ("WINDOWS/FONTS/shrinks.ttf", 10),
                // New, in a folder there: 3 clusters; its name 3 slots.
                ("WINDOWS/FONTS/a new font file.ttf", 1500),
                // A new folder (1 cluster) with a file of 1 cluster.
                ("OTW/TEST.EXE", 100),
            ],
        );
        let space = space(&fs, &[(vec![extra.clone()], true)]).unwrap();
        assert_eq!(space, Space { needed: 2 + 3 + 1 + 1, free, cluster_size: 512 });
        // Without --replace a file there is kept: it takes nothing.
        let kept = super::space(&fs, &[(vec![extra.clone()], false)]).unwrap();
        assert_eq!(kept.needed, 3 + 1 + 1);
        // A later folder's file does not replace an earlier one's without
        // --replace; a file in both is counted once.
        let user = host("space-user", &[("OTW/TEST.EXE", 5000), ("Users/me/notes.txt", 600)]);
        let both = super::space(&fs, &[(vec![extra], true), (vec![user], false)]).unwrap();
        // Users (1 cluster) and me (1), notes.txt (2).
        assert_eq!(both.needed, 7 + 1 + 1 + 2);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_full_folder_takes_clusters_for_its_new_entries() {
        let path = image("space-folder.img", 8192, 1);
        let fs = drive_c(&path);
        fs.create_dir("/Busy").unwrap();
        // 16 slots a cluster: "." and ".." and 14 one-slot names.
        for i in 0..14 {
            fs.write_file(&format!("/Busy/F{i}.TXT"), b"").unwrap();
        }
        assert_eq!(fs.free_slots_at_end("/Busy").unwrap(), 0);
        let files: Vec<(String, usize)> = (0..20).map(|i| (format!("Busy/NEW{i}.TXT"), 0)).collect();
        let files: Vec<(&str, usize)> = files.iter().map(|(p, s)| (p.as_str(), *s)).collect();
        let extra = host("space-busy", &files);
        assert_eq!(space(&fs, &[(vec![extra.clone()], false)]).unwrap().needed, 2);
        // And it is what the sync takes.
        let before = fs.free_cluster_count().unwrap();
        crate::sync(&fs, Path::new(&extra), "", false, &mut Default::default()).unwrap();
        assert_eq!(before - fs.free_cluster_count().unwrap(), 2);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_folder_here_that_is_a_file_there_is_an_error() {
        let path = image("space-clash.img", 8192, 1);
        let fs = drive_c(&path);
        fs.write_file("/OTW", b"x").unwrap();
        let extra = host("space-clash", &[("OTW/TEST.EXE", 1)]);
        assert!(space(&fs, &[(vec![extra], true)]).unwrap_err().contains("is a file on the disk"));
        std::fs::remove_file(path).ok();
    }
}
