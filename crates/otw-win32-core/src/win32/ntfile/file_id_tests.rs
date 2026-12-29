//! A listing's FileId is the file's own number (#2843): WinDirStat lists
//! each folder with FileIdFullDirectoryInformation and counts files of
//! one number once, as hard links of one file.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const PATH: u32 = 0x1_0000;
const IO_STATUS: u32 = 0x1_0800;
const INFO: u32 = 0x1_0900;
const LISTING: u32 = 0x1_1000;

struct Program {
    ctx: ApiContext,
    memory: Sparse,
}

impl Program {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        Self { ctx, memory: Sparse::new(ptr) }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        let args = if self.memory.ptr_size() == 8 { Args::from_wide(&wide, true) } else { Args::narrow(args) };
        SystemCalls::call(&self.ctx, &mut self.memory, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    /// `path` opened to be read, a folder too (FILE_FLAG_BACKUP_SEMANTICS).
    fn open(&mut self, path: &str) -> u32 {
        let text: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.memory.write_bytes(PATH, &text).unwrap();
        let handle = self.call("KERNEL32.dll", "CreateFileW", &[PATH, 1, 7, 0, 3, 0x0200_0000, 0]);
        assert_ne!(handle, u32::MAX, "{path}");
        handle
    }

    /// nFileIndex of GetFileInformationByHandle.
    fn index(&mut self, path: &str) -> u64 {
        let handle = self.open(path);
        assert_eq!(self.call("KERNEL32.dll", "GetFileInformationByHandle", &[handle, INFO]), 1);
        self.call("KERNEL32.dll", "CloseHandle", &[handle]);
        u64::from(self.memory.read_u32(INFO + 44).unwrap()) << 32 | u64::from(self.memory.read_u32(INFO + 48).unwrap())
    }

    /// The entries of `folder`, (name, FileId), in class 38
    /// (FileIdFullDirectoryInformation) or 37 (FileIdBoth...).
    fn list(&mut self, folder: &str, class: u32) -> Vec<(String, u64)> {
        let handle = self.open(folder);
        assert_eq!(self.call("ntdll.dll", "NtQueryDirectoryFile", &[handle, 0, 0, 0, IO_STATUS, LISTING, 0x1000, class, 0, 0, 1]), 0);
        self.call("KERNEL32.dll", "CloseHandle", &[handle]);
        let (id_at, name_at) = if class == 38 { (72, 80) } else { (96, 104) };
        let (mut found, mut at) = (Vec::new(), LISTING);
        loop {
            let length = self.memory.read_u32(at + 60).unwrap() as usize;
            let units: Vec<u16> = self.memory.read_bytes(at + name_at, length).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            found.push((String::from_utf16_lossy(&units), self.memory.read_u64(at + id_at).unwrap()));
            match self.memory.read_u32(at).unwrap() {
                0 => return found,
                next => at += next,
            }
        }
    }
}

fn id(list: &[(String, u64)], name: &str) -> u64 {
    list.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("{name} in {list:?}")).1
}

/// Files of two folders have numbers of their own, those a handle gives;
/// two names of one file share theirs. For 64- and 32-bit programs.
#[cfg(unix)]
#[test]
fn a_listings_file_id_is_the_files_own_number() {
    let drive = crate::win32::crt::TestDir::drive("file-id");
    for folder in ["One", "Two"] {
        std::fs::create_dir_all(drive.join(folder)).unwrap();
        std::fs::write(drive.join(folder).join("a.txt"), folder).unwrap();
    }
    std::fs::hard_link(drive.join("One/a.txt"), drive.join("Two/link.txt")).unwrap();
    for ptr in [8, 4] {
        let mut p = Program::new(ptr);
        for class in [37, 38] {
            let (one, two) = (p.list("C:\\One", class), p.list("C:\\Two", class));
            assert_ne!(id(&one, "a.txt"), id(&two, "a.txt"), "two files");
            assert_eq!(id(&one, "a.txt"), id(&two, "link.txt"), "two names of one file");
            assert_eq!(id(&one, "a.txt"), p.index("C:\\One\\a.txt"));
            assert_eq!(id(&two, "a.txt"), p.index("C:\\Two\\a.txt"));
            assert_eq!(id(&one, "."), p.index("C:\\One"));
            assert_eq!(id(&one, ".."), id(&two, ".."), "one parent");
            assert_ne!(id(&one, "."), id(&two, "."));
        }
    }
}

/// Where files are not told apart (FAT), the path makes the number: the
/// same however the folder is spelled, another for each file.
#[test]
fn a_path_makes_the_number_where_files_have_none() {
    use crate::win32::shares::path_id;
    let a = path_id(b"C:\\One", b"a.txt");
    assert_eq!(a, path_id(b"c:/ONE\\", b"A.TXT"));
    assert_ne!(a, path_id(b"C:\\Two", b"a.txt"));
    assert_ne!(a, path_id(b"C:\\One", b"b.txt"));
    assert_eq!(path_id(b"C:\\One\\Sub", b"."), path_id(b"C:\\One", b"Sub"), "a folder in its own listing and in its parent's");
    assert_eq!(path_id(b"C:\\One\\Sub", b".."), path_id(b"C:\\", b"One"));
}
