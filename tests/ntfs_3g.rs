//! OTW's NTFS against real NTFS: volumes made by mkntfs and filled by
//! ntfs-3g (directories, many files, compressed, fragmented, sparse, hard
//! links, symbolic links, DOS names) read back as ntfs-3g wrote them; and
//! what OTW writes is clean to ntfsfix and reads back the same through
//! ntfs-3g. Skipped without ntfs-3g (ntfsprogs) and FUSE.

// ntfs-3g and FUSE are Unix tools; this test also makes Unix symlinks.
#![cfg(unix)]

#[path = "common/test_dir.rs"]
mod test_dir;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use otw_vm::ntfs::{MemoryVolume, NtfsFileSystem, FILE_ATTRIBUTE_COMPRESSED};

fn tool(name: &str) -> Option<PathBuf> {
    ["/usr/sbin", "/sbin", "/usr/bin", "/bin"].iter().map(|dir| Path::new(dir).join(name)).find(|p| p.exists())
}

struct Tools {
    mkntfs: PathBuf,
    ntfs3g: PathBuf,
    ntfsfix: PathBuf,
}

fn tools() -> Option<Tools> {
    let tools = Tools { mkntfs: tool("mkntfs")?, ntfs3g: tool("ntfs-3g")?, ntfsfix: tool("ntfsfix")? };
    Path::new("/dev/fuse").exists().then_some(tools)
}

fn run(command: &mut Command) -> String {
    let out = command.output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{command:?}: {text}");
    text
}

/// A mounted ntfs-3g file system, unmounted when dropped.
struct Mount(PathBuf);

impl Mount {
    fn new(tools: &Tools, image: &Path, at: &Path, options: &str) -> Option<Self> {
        std::fs::create_dir_all(at).unwrap();
        let out = Command::new(&tools.ntfs3g).arg("-o").arg(options).arg(image).arg(at).output().unwrap();
        if !out.status.success() {
            eprintln!("ntfs-3g cannot mount here ({}): skipped", String::from_utf8_lossy(&out.stderr).trim());
            return None;
        }
        Some(Self(at.to_path_buf()))
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        for _ in 0..20 {
            if Command::new("fusermount").arg("-u").arg(&self.0).status().is_ok_and(|s| s.success()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

fn workdir(tag: &str) -> test_dir::TestDir {
    let dir = test_dir::TestDir::new(&format!("ntfs-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn mkntfs(tools: &Tools, path: &Path, mib: u64) {
    let file = std::fs::File::create(path).unwrap();
    file.set_len(mib << 20).unwrap();
    drop(file);
    run(Command::new(&tools.mkntfs).args(["-F", "-f", "-q", "-L", "OTWTEST"]).arg(path));
}

fn pattern(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn set_xattr(path: &Path, name: &str, value: &[u8]) {
    let script = format!(
        "import os,sys; os.setxattr(sys.argv[1], {name:?}, bytes.fromhex({:?}))",
        value.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    run(Command::new("python3").arg("-c").arg(script).arg(path));
}

/// Every file under `dir` (relative path → contents; directories empty).
fn tree(dir: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let name = path.strip_prefix(base).unwrap().to_string_lossy().into_owned();
            let kind = entry.file_type().unwrap();
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                out.insert(name, None);
                walk(base, &path, out);
            } else {
                out.insert(name, Some(std::fs::read(&path).unwrap()));
            }
        }
    }
    walk(dir, dir, &mut out);
    out
}

fn otw_tree(fs: &NtfsFileSystem, dir: &str, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
    for entry in fs.list(dir).unwrap() {
        let path = if dir.is_empty() { entry.name.clone() } else { format!("{dir}/{}", entry.name) };
        if entry.reparse_tag != 0 {
            continue;
        }
        if entry.directory {
            out.insert(path.clone(), None);
            otw_tree(fs, &path, out);
        } else {
            out.insert(path.clone(), Some(fs.read_file(&path).unwrap()));
        }
    }
}

#[test]
fn volumes_ntfs_3g_wrote_read_back_the_same() {
    let Some(tools) = tools() else {
        eprintln!("no mkntfs/ntfs-3g/FUSE: skipped");
        return;
    };
    let dir = workdir("read");
    let image = dir.join("ntfs.img");
    mkntfs(&tools, &image, 32);
    {
        let Some(mount) = Mount::new(&tools, &image, &dir.join("mnt"), "compression") else { return };
        let root = &mount.0;
        std::fs::create_dir_all(root.join("Docs/Deep")).unwrap();
        std::fs::write(root.join("hello.txt"), b"Hello from ntfs-3g\r\n").unwrap();
        std::fs::write(root.join("Docs/Deep/note.txt"), b"deep").unwrap();
        for i in 0..300 {
            std::fs::write(root.join(format!("Docs/Long file name number {i}.txt")), format!("file {i}\n")).unwrap();
        }
        // Compressed: files made in a compressed directory are.
        std::fs::create_dir(root.join("Packed")).unwrap();
        set_xattr(&root.join("Packed"), "system.ntfs_attrib_be", &0x810u32.to_be_bytes());
        let text: String = (0..30_000).map(|i| format!("line {i} of a compressible file\n")).collect();
        std::fs::write(root.join("Packed/big.txt"), &text).unwrap();
        std::fs::write(root.join("Packed/noise.bin"), pattern(200_000, 3)).unwrap();
        // Fragmented: grown in turns with others.
        let mut frag = Vec::new();
        for i in 0..12u32 {
            let piece = pattern(40_000, 100 + i);
            frag.extend_from_slice(&piece);
            let mut file = std::fs::OpenOptions::new().create(true).append(true).open(root.join("frag.bin")).unwrap();
            std::io::Write::write_all(&mut file, &piece).unwrap();
            drop(file);
            std::fs::write(root.join(format!("filler{i}.bin")), pattern(30_000, i)).unwrap();
        }
        // Sparse: a hole, then data.
        let sparse = std::fs::File::create(root.join("sparse.bin")).unwrap();
        sparse.set_len(5 << 20).unwrap();
        drop(sparse);
        let mut file = std::fs::OpenOptions::new().append(true).open(root.join("sparse.bin")).unwrap();
        std::io::Write::write_all(&mut file, b"end").unwrap();
        drop(file);
        std::fs::hard_link(root.join("hello.txt"), root.join("Docs/hardlink.txt")).unwrap();
        // ntfs-3g makes symbolic links the Interix way (a system file);
        // a Windows symbolic link is a reparse point, set here by hand.
        std::os::unix::fs::symlink("hello.txt", root.join("sym.txt")).unwrap();
        std::fs::write(root.join("winlink.txt"), b"").unwrap();
        let target: Vec<u8> = "hello.txt".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let mut reparse = Vec::new();
        reparse.extend_from_slice(&0xa000_000cu32.to_le_bytes());
        reparse.extend_from_slice(&((12 + target.len() * 2) as u16).to_le_bytes());
        reparse.extend_from_slice(&0u16.to_le_bytes());
        for value in [0u16, target.len() as u16, target.len() as u16, target.len() as u16] {
            reparse.extend_from_slice(&value.to_le_bytes());
        }
        reparse.extend_from_slice(&1u32.to_le_bytes());
        reparse.extend_from_slice(&target);
        reparse.extend_from_slice(&target);
        set_xattr(&root.join("winlink.txt"), "system.ntfs_reparse_data", &reparse);
        std::fs::write(root.join("A long file name.txt"), b"dos").unwrap();
        set_xattr(&root.join("A long file name.txt"), "system.ntfs_dos_name", b"ALONGF~1.TXT");
    }
    run(Command::new(&tools.ntfsfix).arg("-n").arg(&image));
    let expected = {
        let mount = Mount::new(&tools, &image, &dir.join("mnt"), "ro").unwrap();
        tree(&mount.0)
    };

    let fs = NtfsFileSystem::new(std::fs::read(&image).unwrap()).unwrap();
    assert_eq!(fs.volume_label(), "OTWTEST");
    assert_eq!(fs.version(), (3, 1));
    let mut got = BTreeMap::new();
    otw_tree(&fs, "", &mut got);
    let interix = got.remove("sym.txt").flatten().unwrap();
    assert!(interix.starts_with(b"IntxLNK"), "{interix:?}");
    let expected: BTreeMap<_, _> = expected.into_iter().filter(|(k, _)| !k.starts_with('$')).collect();
    assert_eq!(got.keys().collect::<Vec<_>>(), expected.keys().collect::<Vec<_>>());
    for (path, contents) in &expected {
        assert_eq!(&got[path], contents, "{path}");
    }
    // What ntfs-3g stored the way it is meant to be.
    let packed = fs.entry("Packed/big.txt").unwrap();
    assert_ne!(packed.attributes & FILE_ATTRIBUTE_COMPRESSED, 0);
    assert!(packed.allocated < packed.size / 2, "{packed:?}");
    assert_eq!(fs.entry("hello.txt").unwrap().links, 2);
    assert_eq!(fs.read_file("docs/HARDLINK.TXT").unwrap(), b"Hello from ntfs-3g\r\n");
    // A Windows symbolic link (relative) is followed for reading; its
    // entry is the link's own.
    assert_eq!(fs.read_file("winlink.txt").unwrap(), b"Hello from ntfs-3g\r\n");
    assert_eq!(fs.entry("winlink.txt").unwrap().reparse_tag, 0xa000_000c);
    let listed = fs.list("").unwrap();
    let dos = listed.iter().find(|e| e.name == "A long file name.txt").unwrap();
    assert_eq!(dos.short_name, "ALONGF~1.TXT");
    assert_eq!(fs.read_file("alongf~1.txt").unwrap(), b"dos");
    assert!(listed.iter().all(|e| !e.name.starts_with('$')));
    assert_eq!(fs.list("Docs").unwrap().len(), 300 + 2);
    // mkntfs empties the $LogFile: clean, so it would be written.
    let writable = NtfsFileSystem::from_volume(Arc::new(MemoryVolume::new(std::fs::read(&image).unwrap()))).unwrap();
    assert!(writable.writable(), "{:?}", writable.read_only_reason());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_otw_writes_is_clean_to_ntfsfix_and_ntfs_3g() {
    let Some(tools) = tools() else {
        eprintln!("no mkntfs/ntfs-3g/FUSE: skipped");
        return;
    };
    let dir = workdir("write");
    let image = dir.join("ntfs.img");
    mkntfs(&tools, &image, 64);
    {
        let Some(mount) = Mount::new(&tools, &image, &dir.join("mnt"), "rw") else { return };
        std::fs::create_dir(mount.0.join("Existing")).unwrap();
        std::fs::write(mount.0.join("Existing/kept.txt"), b"kept").unwrap();
        std::fs::write(mount.0.join("replace me.txt"), pattern(100_000, 1)).unwrap();
    }
    let volume = Arc::new(MemoryVolume::new(std::fs::read(&image).unwrap()));
    let fs = NtfsFileSystem::from_volume(volume.clone()).unwrap();
    assert!(fs.writable(), "{:?}", fs.read_only_reason());

    let mut expected: BTreeMap<String, Option<Vec<u8>>> = BTreeMap::new();
    // What a browser does with a download: a part file grown, renamed.
    fs.create_dir("/My Documents").unwrap();
    fs.create_dir("/My Documents/Downloads").unwrap();
    let setup = pattern(3_000_000, 2);
    fs.write_file("/My Documents/Downloads/setup.exe.part", &setup[..1_000_000]).unwrap();
    fs.write_file("/My Documents/Downloads/setup.exe.part", &setup).unwrap();
    fs.rename("/My Documents/Downloads/setup.exe.part", "/My Documents/Downloads/setup.exe").unwrap();
    expected.insert("My Documents".into(), None);
    expected.insert("My Documents/Downloads".into(), None);
    expected.insert("My Documents/Downloads/setup.exe".into(), Some(setup));
    // Many small files (a profile), some removed, the directory moved.
    fs.create_dir("/Profile").unwrap();
    for i in 0..400 {
        fs.write_file(&format!("/Profile/cache entry number {i}.bin"), &pattern(100 + i * 37, i as u32)).unwrap();
    }
    for i in (0..400).step_by(3) {
        fs.remove(&format!("/Profile/cache entry number {i}.bin")).unwrap();
    }
    fs.create_dir("/Old").unwrap();
    fs.rename("/Profile", "/Old/Profile").unwrap();
    expected.insert("Old".into(), None);
    expected.insert("Old/Profile".into(), None);
    for i in (0..400).filter(|i| i % 3 != 0) {
        expected.insert(format!("Old/Profile/cache entry number {i}.bin"), Some(pattern(100 + i * 37, i as u32)));
    }
    // Next to what ntfs-3g made: replaced, added to, left.
    fs.write_file("/replace me.txt", b"now short").unwrap();
    fs.write_file("/Existing/added.txt", b"added").unwrap();
    fs.write_file("/NOTES.TXT", b"8.3 name").unwrap();
    expected.insert("replace me.txt".into(), Some(b"now short".to_vec()));
    expected.insert("Existing".into(), None);
    expected.insert("Existing/kept.txt".into(), Some(b"kept".to_vec()));
    expected.insert("Existing/added.txt".into(), Some(b"added".to_vec()));
    expected.insert("NOTES.TXT".into(), Some(b"8.3 name".to_vec()));
    // Made and removed again.
    fs.create_dir("/Temp").unwrap();
    fs.write_file("/Temp/x.tmp", b"x").unwrap();
    fs.remove("/Temp/x.tmp").unwrap();
    fs.remove("/Temp").unwrap();
    // Times set as SetFileTime sets them (#753), to the 100 ns.
    const WRITTEN: u64 = 130_000_000_001_234_567;
    const ACCESSED: u64 = 131_000_000_007_654_321;
    fs.set_times("/Existing/added.txt", Some(125_000_000_000_000_000), Some(WRITTEN), Some(ACCESSED)).unwrap();
    fs.set_times("/Old", None, Some(WRITTEN), None).unwrap();

    let written = dir.join("written.img");
    std::fs::write(&written, volume.image()).unwrap();
    let report = run(Command::new(&tools.ntfsfix).arg("-n").arg(&written));
    assert!(report.contains("processed successfully"), "{report}");
    assert!(!report.to_lowercase().contains("corrupt"), "{report}");
    // OTW reads back what it wrote.
    let again = NtfsFileSystem::new(volume.image()).unwrap();
    let mut got = BTreeMap::new();
    otw_tree(&again, "", &mut got);
    assert_eq!(got, expected);
    // So does ntfs-3g, and it can change it further.
    {
        let mount = Mount::new(&tools, &written, &dir.join("mnt"), "rw").unwrap();
        // (Before anything is read, which may move an access time.)
        let unix_ns = |nt: u64| (nt - 116_444_736_000_000_000) as u128 * 100;
        let since = |time: std::io::Result<std::time::SystemTime>| time.unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let added = std::fs::metadata(mount.0.join("Existing/added.txt")).unwrap();
        assert_eq!(since(added.modified()), unix_ns(WRITTEN), "the write time ntfs-3g reads");
        assert_eq!(since(added.accessed()), unix_ns(ACCESSED), "the access time ntfs-3g reads");
        assert_eq!(since(std::fs::metadata(mount.0.join("Old")).unwrap().modified()), unix_ns(WRITTEN), "a directory's");
        let seen: BTreeMap<_, _> = tree(&mount.0).into_iter().filter(|(k, _)| !k.starts_with('$')).collect();
        assert_eq!(seen.keys().collect::<Vec<_>>(), expected.keys().collect::<Vec<_>>());
        for (path, contents) in &expected {
            assert_eq!(&seen[path], contents, "{path}");
        }
        std::fs::write(mount.0.join("Old/Profile/after.txt"), b"ntfs-3g").unwrap();
        std::fs::remove_file(mount.0.join("Old/Profile/cache entry number 1.bin")).unwrap();
    }
    run(Command::new(&tools.ntfsfix).arg("-n").arg(&written));
    let after = NtfsFileSystem::new(std::fs::read(&written).unwrap()).unwrap();
    assert_eq!(after.read_file("Old/Profile/after.txt").unwrap(), b"ntfs-3g");
    assert!(after.read_file("Old/Profile/cache entry number 1.bin").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
