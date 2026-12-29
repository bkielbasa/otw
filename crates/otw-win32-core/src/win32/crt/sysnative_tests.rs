//! Sysnative for a 32-bit WOW64 process (#2548): answered from `SYSTEM32`
//! first, then `SYSTEM` (OTW's 64-bit system folder), never from `SysWOW64`,
//! and present only when WOW64 file system redirection is on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::{gdi::dib_view_tests::Views, unicode, ApiContext, GuestMemory};

const ARG1: u32 = 0x0002_0000;
const ARG2: u32 = 0x0002_1000;
const OUT: u32 = 0x0002_2000;
const COUNT: u32 = 0x0002_3000;
const OLD_VALUE: u32 = 0x0002_3100;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const INVALID: u32 = u32::MAX;
const DIRECTORY: u32 = 0x10;

struct Program {
    ctx: ApiContext,
    memory: Views,
    x64: bool,
    root: std::path::PathBuf,
}

impl Program {
    fn wow64(tag: &str) -> Self {
        Self::make(tag, false, true)
    }

    fn x64(tag: &str) -> Self {
        Self::make(tag, true, false)
    }

    fn win95(tag: &str) -> Self {
        Self::make(tag, false, false)
    }

    fn make(tag: &str, x64: bool, needs_nt: bool) -> Self {
        let root = super::TestDir::drive(&format!("sysnative-{tag}")).kept();
        for dir in ["WINDOWS/SYSTEM", "WINDOWS/SYSTEM32", "WINDOWS/SysWOW64", "TEMP"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.needs_nt = needs_nt;
        }
        Self { ctx, memory: Views::new(if x64 { 8 } else { 4 }), x64, root }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    fn wide(&mut self, va: u32, text: &str) -> u32 {
        unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
        va
    }

    fn disable_redirection(&mut self) -> u32 {
        assert_eq!(self.call("KERNEL32.dll", "Wow64DisableWow64FsRedirection", &[OLD_VALUE]), 1);
        self.memory.read_u32(OLD_VALUE).unwrap()
    }

    fn revert_redirection(&mut self, old: u32) {
        assert_eq!(self.call("KERNEL32.dll", "Wow64RevertWow64FsRedirection", &[old]), 1);
    }

    fn write_guest(&mut self, path: &str, data: &[u8]) {
        let at = self.wide(ARG1, path);
        let handle = self.call("KERNEL32.dll", "CreateFileW", &[at, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0]);
        assert_ne!(handle, INVALID, "CreateFileW({path}) failed: {}", self.error());
        self.memory.write_bytes(OUT, data).unwrap();
        assert_eq!(self.call("KERNEL32.dll", "WriteFile", &[handle, OUT, data.len() as u32, COUNT, 0]), 1);
        assert_eq!(self.call("KERNEL32.dll", "CloseHandle", &[handle]), 1);
    }

    fn read_guest(&mut self, path: &str) -> Result<Vec<u8>, u32> {
        let at = self.wide(ARG1, path);
        let handle = self.call("KERNEL32.dll", "CreateFileW", &[at, GENERIC_READ, 1, 0, OPEN_EXISTING, 0, 0]);
        if handle == INVALID {
            return Err(self.error());
        }
        assert_eq!(self.call("KERNEL32.dll", "ReadFile", &[handle, OUT, 256, COUNT, 0]), 1);
        let len = self.memory.read_u32(COUNT).unwrap() as usize;
        let bytes = self.memory.read_bytes(OUT, len).unwrap();
        assert_eq!(self.call("KERNEL32.dll", "CloseHandle", &[handle]), 1);
        Ok(bytes)
    }

    fn attributes(&mut self, path: &str) -> Result<u32, u32> {
        let at = self.wide(ARG1, path);
        let value = self.call("KERNEL32.dll", "GetFileAttributesW", &[at]);
        if value == INVALID { Err(self.error()) } else { Ok(value) }
    }

    fn search(&mut self, folder: Option<&str>, name: &str) -> Option<String> {
        let folder_va = folder.map_or(0, |f| self.wide(ARG1, f));
        let name_va = self.wide(ARG2, name);
        let len = self.call("KERNEL32.dll", "SearchPathW", &[folder_va, name_va, 0, 260, OUT, 0]);
        (len != 0).then(|| String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, OUT)))
    }

    fn find_all(&mut self, pattern: &str) -> Result<Vec<(String, u32)>, u32> {
        let at = self.wide(ARG1, pattern);
        let handle = self.call("KERNEL32.dll", "FindFirstFileW", &[at, OUT]);
        if handle == INVALID {
            return Err(self.error());
        }
        let mut found = Vec::new();
        loop {
            let name = String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, OUT + 44));
            found.push((name, self.memory.read_u32(OUT + 32).unwrap()));
            if self.call("KERNEL32.dll", "FindNextFileW", &[handle, OUT]) == 0 {
                break;
            }
        }
        assert_eq!(self.call("KERNEL32.dll", "FindClose", &[handle]), 1);
        Ok(found)
    }
}

#[test]
fn written_to_system32_with_redirector_off_is_found_through_sysnative() {
    let mut p = Program::wow64("roundtrip");
    let old = p.disable_redirection();
    p.write_guest("C:\\Windows\\System32\\from_off.tst", b"in-system32");
    assert!(p.root.join("WINDOWS/SYSTEM32/from_off.tst").is_file());
    assert!(!p.root.join("WINDOWS/SYSTEM/from_off.tst").exists());
    assert!(!p.root.join("WINDOWS/SysWOW64/from_off.tst").exists());
    // While redirection is off, System32 sees it and Sysnative is not redirected.
    assert_eq!(p.read_guest("C:\\Windows\\System32\\from_off.tst").as_deref(), Ok(b"in-system32".as_slice()));
    assert_eq!(p.attributes("C:\\Windows\\Sysnative\\from_off.tst"), Err(3));
    p.revert_redirection(old);

    // Redirection back on: System32 looks in SysWOW64 (missing), Sysnative sees System32's file.
    assert_eq!(p.attributes("C:\\Windows\\System32\\from_off.tst"), Err(2));
    assert!(p.attributes("C:\\Windows\\Sysnative\\from_off.tst").is_ok());
    assert_eq!(p.read_guest("C:\\Windows\\Sysnative\\from_off.tst").as_deref(), Ok(b"in-system32".as_slice()));
    assert_eq!(
        p.search(Some("C:\\Windows\\Sysnative"), "from_off.tst").as_deref(),
        Some("C:\\Windows\\Sysnative\\from_off.tst"),
    );
    assert_eq!(p.find_all("C:\\Windows\\Sysnative\\from_off.tst").unwrap(), [("from_off.tst".into(), 11)]);
}

#[test]
fn built_in_files_in_system_are_still_found_through_sysnative() {
    let root = super::TestDir::drive("sysnative-builtin").kept();
    super::prepare_drive();
    let mut p = Program {
        ctx: ApiContext::default(),
        memory: Views::new(4),
        x64: false,
        root,
    };
    p.ctx.shared.borrow_mut().needs_nt = true;
    // CMD.EXE lives in WINDOWS/SYSTEM, not WINDOWS/SYSTEM32.
    assert!(!p.root.join("WINDOWS/SYSTEM32/CMD.EXE").exists() && !p.root.join("WINDOWS/SYSTEM32/cmd.exe").exists());
    assert!(p.attributes("C:\\Windows\\Sysnative").unwrap() & DIRECTORY != 0);
    assert!(p.attributes("C:\\Windows\\Sysnative\\cmd.exe").is_ok());
    assert!(p.read_guest("C:\\Windows\\Sysnative\\cmd.exe").unwrap().starts_with(b"MZ"));
    assert_eq!(
        p.search(Some("C:\\Windows\\Sysnative"), "cmd.exe").as_deref(),
        Some("C:\\Windows\\Sysnative\\cmd.exe"),
    );
    assert_eq!(p.find_all("C:\\Windows\\Sysnative\\cmd.exe").unwrap().len(), 1);
    let listed: Vec<String> = p.find_all("C:\\Windows\\Sysnative\\*.exe").unwrap().into_iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
    assert!(listed.contains(&"cmd.exe".to_string()), "{listed:?}");
}

#[test]
fn sysnative_prefers_system32_over_system_and_never_uses_syswow64() {
    let mut p = Program::wow64("precedence");
    std::fs::write(p.root.join("WINDOWS/SYSTEM32/both.dat"), b"from-system32-long").unwrap();
    std::fs::write(p.root.join("WINDOWS/SYSTEM/both.dat"), b"short").unwrap();
    std::fs::write(p.root.join("WINDOWS/SYSTEM/only_system.dat"), b"from-system").unwrap();
    std::fs::write(p.root.join("WINDOWS/SysWOW64/only_wow.dat"), b"from-wow64").unwrap();

    // SYSTEM32 comes before SYSTEM.
    assert_eq!(p.read_guest("C:\\Windows\\Sysnative\\both.dat").as_deref(), Ok(b"from-system32-long".as_slice()));
    let found = p.find_all("C:\\Windows\\Sysnative\\*.dat").unwrap();
    assert_eq!(found, [("both.dat".into(), 18), ("only_system.dat".into(), 11)]);

    // SysWOW64 is never shown through Sysnative or SYSTEM in a WOW64 process.
    assert_eq!(p.attributes("C:\\Windows\\Sysnative\\only_wow.dat"), Err(2));
    assert_eq!(p.read_guest("C:\\Windows\\Sysnative\\only_wow.dat"), Err(2));
    assert_eq!(p.search(Some("C:\\Windows\\Sysnative"), "only_wow.dat"), None);
    assert_eq!(p.find_all("C:\\Windows\\Sysnative\\only_wow.dat"), Err(2));
    let wow_path = p.wide(ARG1, "C:\\Windows\\Sysnative\\only_wow.dat");
    assert_eq!(p.call("KERNEL32.dll", "DeleteFileW", &[wow_path]), 0);
    assert_eq!(p.error(), 2);
    assert!(p.root.join("WINDOWS/SysWOW64/only_wow.dat").is_file());

    // Deleting through Sysnative removes SYSTEM32's copy first, then SYSTEM's.
    let both_path = p.wide(ARG1, "C:\\Windows\\Sysnative\\both.dat");
    assert_eq!(p.call("KERNEL32.dll", "DeleteFileW", &[both_path]), 1);
    assert!(!p.root.join("WINDOWS/SYSTEM32/both.dat").exists());
    assert!(p.root.join("WINDOWS/SYSTEM/both.dat").is_file());
    assert_eq!(p.read_guest("C:\\Windows\\Sysnative\\both.dat").as_deref(), Ok(b"short".as_slice()));
    assert_eq!(p.call("KERNEL32.dll", "DeleteFileW", &[both_path]), 1);
    assert!(!p.root.join("WINDOWS/SYSTEM/both.dat").exists());

    // Moving through Sysnative moves from SYSTEM (when absent in SYSTEM32) into SYSTEM32.
    let from = p.wide(ARG1, "C:\\Windows\\Sysnative\\only_system.dat");
    let to = p.wide(ARG2, "C:\\Windows\\Sysnative\\moved.dat");
    assert_eq!(p.call("KERNEL32.dll", "MoveFileW", &[from, to]), 1);
    assert!(!p.root.join("WINDOWS/SYSTEM/only_system.dat").exists());
    assert_eq!(std::fs::read(p.root.join("WINDOWS/SYSTEM32/moved.dat")).unwrap(), b"from-system");
}

#[test]
fn creating_through_sysnative_writes_to_system32() {
    let mut p = Program::wow64("create");
    p.write_guest("C:\\Windows\\Sysnative\\created.txt", b"native-new");
    assert_eq!(std::fs::read(p.root.join("WINDOWS/SYSTEM32/created.txt")).unwrap(), b"native-new");
    assert!(!p.root.join("WINDOWS/SYSTEM/created.txt").exists());
    assert!(!p.root.join("WINDOWS/SysWOW64/created.txt").exists());

    // Visible at C:\Windows\System32\created.txt when redirection is disabled.
    let old = p.disable_redirection();
    assert_eq!(p.read_guest("C:\\Windows\\System32\\created.txt").as_deref(), Ok(b"native-new".as_slice()));
    p.revert_redirection(old);
}

/// What only `SYSTEM` has is written there, by a 32-bit program's
/// `Sysnative` and a 64-bit one's `System32`: opened to write, emptied,
/// its attributes set, moved over; never a second copy in `SYSTEM32`.
#[test]
fn a_file_only_in_system_is_written_there() {
    for (x64, folder) in [(false, "C:\\Windows\\Sysnative"), (true, "C:\\Windows\\System32")] {
        // (Made here: the drive is the last one made.)
        let mut p = if x64 { Program::x64("write64") } else { Program::wow64("write32") };
        let path = format!("{folder}\\updated.dll");
        let (in_system, in_system32) = (p.root.join("WINDOWS/SYSTEM/updated.dll"), p.root.join("WINDOWS/SYSTEM32/updated.dll"));
        std::fs::write(&in_system, b"old contents").unwrap();
        // OPEN_EXISTING to write.
        let at = p.wide(ARG1, &path);
        let handle = p.call("KERNEL32.dll", "CreateFileW", &[at, GENERIC_WRITE, 0, 0, OPEN_EXISTING, 0, 0]);
        assert_ne!(handle, INVALID, "{path}: {}", p.error());
        p.memory.write_bytes(OUT, b"new").unwrap();
        assert_eq!(p.call("KERNEL32.dll", "WriteFile", &[handle, OUT, 3, COUNT, 0]), 1);
        assert_eq!(p.call("KERNEL32.dll", "CloseHandle", &[handle]), 1);
        assert_eq!(std::fs::read(&in_system).unwrap(), b"new contents", "{path}");
        // CREATE_ALWAYS.
        p.write_guest(&path, b"replaced");
        assert_eq!(std::fs::read(&in_system).unwrap(), b"replaced", "{path}");
        assert_eq!(p.read_guest(&path).as_deref(), Ok(b"replaced".as_slice()));
        // CREATE_NEW: it is there.
        let at = p.wide(ARG1, &path);
        assert_eq!(p.call("KERNEL32.dll", "CreateFileW", &[at, GENERIC_WRITE, 0, 0, 1, 0, 0]), INVALID);
        assert_eq!(p.error(), 80, "{path}");
        // MoveFileEx(MOVEFILE_REPLACE_EXISTING) over it.
        std::fs::write(p.root.join("TEMP/next.dll"), b"moved").unwrap();
        let (from, to) = (p.wide(ARG1, "C:\\TEMP\\next.dll"), p.wide(ARG2, &path));
        assert_eq!(p.call("KERNEL32.dll", "MoveFileExW", &[from, to, 1]), 1, "{path}: {}", p.error());
        assert_eq!(std::fs::read(&in_system).unwrap(), b"moved", "{path}");
        assert!(!in_system32.exists(), "{path}: no second copy");
        // One in both is SYSTEM32's.
        std::fs::write(&in_system32, b"first").unwrap();
        p.write_guest(&path, b"mine");
        assert_eq!((std::fs::read(&in_system).unwrap(), std::fs::read(&in_system32).unwrap()), (b"moved".to_vec(), b"mine".to_vec()), "{path}");
    }
}

/// A file of `SYSTEM` that is protected there (bcdboot.exe) is refused to
/// a write through `Sysnative` and `System32` too, and OPEN_ALWAYS to read
/// opens it.
#[test]
fn a_protected_file_of_system_is_not_written_through_system32() {
    for (x64, path) in [(false, "C:\\Windows\\Sysnative\\bcdboot.exe"), (true, "C:\\Windows\\System32\\bcdboot.exe")] {
        let mut p = if x64 { Program::x64("own64") } else { Program::wow64("own32") };
        crate::win32::system_programs::install(&p.root);
        let at = p.wide(ARG1, path);
        for disposition in [CREATE_ALWAYS, OPEN_EXISTING] {
            assert_eq!(p.call("KERNEL32.dll", "CreateFileW", &[at, GENERIC_WRITE, 0, 0, disposition, 0, 0]), INVALID);
            assert_eq!(p.error(), 5, "{path}, {disposition}");
        }
        assert_eq!(p.call("KERNEL32.dll", "DeleteFileW", &[at]), 0);
        assert_eq!(p.error(), 5, "{path}");
        let handle = p.call("KERNEL32.dll", "CreateFileW", &[at, GENERIC_READ, 1, 0, 4, 0, 0]);
        assert_ne!(handle, INVALID, "{path}: {}", p.error());
        assert_eq!(p.call("KERNEL32.dll", "CloseHandle", &[handle]), 1);
        assert!(!p.root.join("WINDOWS/SYSTEM32/bcdboot.exe").exists(), "{path}: no second copy");
    }
}

/// Folders of `SYSTEM` and what is in them, further down too: found,
/// read, listed, written, made into and deleted.
#[test]
fn what_is_in_a_subfolder_of_system_is_found() {
    for (x64, folder) in [(false, "C:\\Windows\\Sysnative"), (true, "C:\\Windows\\System32")] {
        let mut p = if x64 { Program::x64("sub64") } else { Program::wow64("sub32") };
        let sub = p.root.join("WINDOWS/SYSTEM/Vendor/x64");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("driver.dat"), b"data").unwrap();
        let file = format!("{folder}\\vendor\\x64\\driver.dat");
        assert_eq!(p.read_guest(&file).as_deref(), Ok(b"data".as_slice()), "{file}");
        assert!(p.attributes(&format!("{folder}\\Vendor")).unwrap() & DIRECTORY != 0);
        assert_eq!(p.find_all(&file).unwrap(), [("driver.dat".into(), 4)]);
        assert!(p.find_all(&format!("{folder}\\*")).unwrap().iter().any(|(name, _)| name == "Vendor"), "{folder}");
        let names = |p: &mut Program| -> Vec<String> { p.find_all(&format!("{folder}\\Vendor\\x64\\*.dat")).unwrap().into_iter().map(|(name, _)| name).collect() };
        assert_eq!(names(&mut p), ["driver.dat"]);
        p.write_guest(&file, b"changed");
        assert_eq!(std::fs::read(sub.join("driver.dat")).unwrap(), b"changed");
        // A new file in a folder only SYSTEM has.
        p.write_guest(&format!("{folder}\\Vendor\\x64\\new.dat"), b"new");
        assert_eq!(std::fs::read(sub.join("new.dat")).unwrap(), b"new");
        // The folder in both: each file from where it is.
        std::fs::create_dir_all(p.root.join("WINDOWS/SYSTEM32/Vendor/x64")).unwrap();
        std::fs::write(p.root.join("WINDOWS/SYSTEM32/Vendor/x64/own.dat"), b"own").unwrap();
        assert_eq!(names(&mut p), ["driver.dat", "new.dat", "own.dat"]);
        let at = p.wide(ARG1, &file);
        assert_eq!(p.call("KERNEL32.dll", "DeleteFileW", &[at]), 1);
        assert!(!sub.join("driver.dat").exists());
        assert_eq!(p.read_guest(&file), Err(2));
        assert_eq!(p.attributes(&format!("{folder}\\Nobody\\x.dat")), Err(3));
    }
}

#[test]
fn sysnative_is_not_redirected_in_64_bit_or_windows_95_or_when_disabled() {
    for mut p in [Program::x64("64bit"), Program::win95("win95")] {
        std::fs::write(p.root.join("WINDOWS/SYSTEM32/native.txt"), b"64").unwrap();
        std::fs::write(p.root.join("WINDOWS/SYSTEM/legacy.txt"), b"sys").unwrap();
        assert_eq!(p.attributes("C:\\Windows\\Sysnative"), Err(2));
        assert_eq!(p.attributes("C:\\Windows\\Sysnative\\native.txt"), Err(3));
        assert_eq!(p.attributes("C:\\Windows\\Sysnative\\legacy.txt"), Err(3));
        assert_eq!(p.read_guest("C:\\Windows\\Sysnative\\native.txt"), Err(3));
        assert_eq!(p.search(Some("C:\\Windows\\Sysnative"), "native.txt"), None);
    }
}

#[test]
fn load_library_and_nt_directory_listing_follow_sysnative_order() {
    let mut p = Program::wow64("load-ntdir");
    // Minimal 32-bit and 64-bit PE DLL images (enough for LoadLibrary / AS_DATAFILE).
    let pe = |is64: bool| {
        let mut img = vec![0u8; 0x200];
        img[..2].copy_from_slice(b"MZ");
        img[0x3C] = 0x80;
        img[0x80..0x84].copy_from_slice(b"PE\0\0");
        img[0x84..0x86].copy_from_slice(&(if is64 { 0x8664u16 } else { 0x014Cu16 }).to_le_bytes());
        img[0x94..0x96].copy_from_slice(&(if is64 { 0xF0u16 } else { 0xE0u16 }).to_le_bytes());
        img[0x96..0x98].copy_from_slice(&0x2102u16.to_le_bytes());
        img[0x98..0x9A].copy_from_slice(&(if is64 { 0x20Bu16 } else { 0x10Bu16 }).to_le_bytes());
        img[0xD0..0xD4].copy_from_slice(&0x1000u32.to_le_bytes());
        img[0xD4..0xD8].copy_from_slice(&0x200u32.to_le_bytes());
        img
    };

    std::fs::write(p.root.join("WINDOWS/SYSTEM/builtin_only.exe"), b"MZ-sys-only").unwrap();
    std::fs::write(p.root.join("WINDOWS/SysWOW64/wow_only.exe"), b"MZ-wow").unwrap();

    // LoadLibraryW / LoadLibraryExW(AS_DATAFILE) via Sysnative: never falls back to SysWOW64.
    std::fs::write(p.root.join("WINDOWS/SysWOW64/wow_only.dll"), pe(false)).unwrap();
    std::fs::write(p.root.join("WINDOWS/SYSTEM/sys64.dll"), pe(true)).unwrap();
    let wow_dll = p.wide(ARG1, "C:\\Windows\\Sysnative\\wow_only.dll");
    assert_eq!(p.call("KERNEL32.dll", "LoadLibraryW", &[wow_dll]), 0);
    assert_eq!(p.call("KERNEL32.dll", "LoadLibraryExW", &[wow_dll, 0, 0x2]), 0);
    let sys_dll = p.wide(ARG1, "C:\\Windows\\Sysnative\\sys64.dll");
    let handle = p.call("KERNEL32.dll", "LoadLibraryExW", &[sys_dll, 0, 0x2]);
    assert_ne!(handle, 0);
    assert_eq!(p.call("KERNEL32.dll", "FreeLibrary", &[handle]), 1);

    // NtQueryDirectoryFile on an open handle to C:\Windows\Sysnative lists SYSTEM32 + SYSTEM, never SysWOW64.
    std::fs::write(p.root.join("WINDOWS/SYSTEM32/s32_item.bin"), b"1234").unwrap();
    let dir_va = p.wide(ARG1, "C:\\Windows\\Sysnative");
    let dir_handle = p.call("KERNEL32.dll", "CreateFileW", &[dir_va, GENERIC_READ, 7, 0, OPEN_EXISTING, 0x0200_0000, 0]);
    assert_ne!(dir_handle, INVALID);
    // FileNamesInformation (class 12).
    assert_eq!(p.call("ntdll.dll", "NtQueryDirectoryFile", &[dir_handle, 0, 0, 0, COUNT, OUT, 0x1000, 12, 0, 0, 1]), 0);
    let mut listed = Vec::new();
    let mut at = OUT;
    loop {
        let next = p.memory.read_u32(at).unwrap();
        let name_bytes = p.memory.read_u32(at + 8).unwrap() as usize;
        let raw = p.memory.read_bytes(at + 12, name_bytes).unwrap();
        let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        listed.push(String::from_utf16_lossy(&units).to_ascii_lowercase());
        if next == 0 {
            break;
        }
        at += next;
    }
    assert_eq!(p.call("KERNEL32.dll", "CloseHandle", &[dir_handle]), 1);
    assert!(listed.contains(&"s32_item.bin".to_string()), "{listed:?}");
    assert!(listed.contains(&"builtin_only.exe".to_string()), "{listed:?}");
    assert!(!listed.contains(&"wow_only.exe".to_string()), "{listed:?}");
    assert!(!listed.contains(&"wow_only.dll".to_string()), "{listed:?}");
}

#[test]
fn sysnative_makes_system32_when_drive_only_had_system() {
    let root = super::TestDir::drive("sysnative-only-system").kept();
    std::fs::create_dir_all(root.join("WINDOWS/SYSTEM")).unwrap();
    std::fs::write(root.join("WINDOWS/SYSTEM/CMD.EXE"), b"MZ cmd").unwrap();
    let mut p = Program {
        ctx: ApiContext::default(),
        memory: Views::new(4),
        x64: false,
        root,
    };
    p.ctx.shared.borrow_mut().needs_nt = true;
    assert!(p.attributes("C:\\Windows\\Sysnative").unwrap() & DIRECTORY != 0);
    assert_eq!(p.attributes("C:\\Windows\\Sysnative\\missing.dll"), Err(2));
    p.write_guest("C:\\Windows\\Sysnative\\added.txt", b"ok");
    assert_eq!(std::fs::read(p.root.join("WINDOWS/SYSTEM32/added.txt")).unwrap(), b"ok");
}

