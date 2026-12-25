//! A drive's volume and the disk as devices (#1990), replayed in a 32-bit
//! and a 64-bit process against what Windows Server 2025 printed for an
//! elevated and an unprivileged caller (`scripts/windows-oracle/vol1990.c`,
//! run 51661825719, x86 and x64 the same; `testdata/vol1990-windows.txt`).
//! Total Commander's CreateFile("\\.\c:", READ_CONTROL, OPEN_ALWAYS) made
//! a file named "c:" in the drive's root.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::*;
use crate::win32::nt6::testing::{guest_string, Sparse};
use crate::win32::security::{Sid, Token};

const WINDOWS: &str = include_str!("../testdata/vol1990-windows.txt");
const NAME: u32 = 0x0001_0000;
const OUT: u32 = 0x0002_0000;
const GOT: u32 = 0x0003_0000;
const INPUT: u32 = 0x0003_1000;
const STRINGS: u32 = 0x0003_2000;
const UNTOUCHED: u32 = 0xCDCD_CDCD;
const DEAD: u32 = 0xDEAD;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Process {
    fn new(x64: bool, elevated: bool) -> Process {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().token = Token::user("Administrator", Sid::new(5, &[21, 1, 2, 3, 500]), true, "C:\\Users\\Administrator", elevated);
        Process { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    /// A KERNEL32 call, the last error 0xDEAD before it (as the probe's
    /// SetLastError): its value and the last error after.
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = DEAD;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, DEAD).unwrap();
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn invalid(&self) -> u64 {
        if self.x64 { u64::MAX } else { u64::from(u32::MAX) }
    }

    fn open(&mut self, path: &str, access: u32, share: u32, disposition: u32, flags: u32) -> (Option<u64>, u32) {
        self.m.write_bytes(NAME, &guest_string("W", path)).unwrap();
        let (handle, error) = self.call("CreateFileW", &[u64::from(NAME), u64::from(access), u64::from(share), 0, u64::from(disposition), u64::from(flags), 0]);
        ((handle != self.invalid()).then_some(handle), error)
    }

    fn u32(&mut self, at: u32) -> u32 {
        self.m.read_u32(OUT + at).unwrap()
    }

    fn u64(&mut self, at: u32) -> u64 {
        u64::from(self.u32(at)) | u64::from(self.u32(at + 4)) << 32
    }

    fn wide(&mut self, at: u32) -> String {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut self.m, at))
    }
}

const PATHS: [&str; 10] = ["\\\\.\\C:", "\\\\.\\c:", "\\\\?\\C:", "\\\\.\\C:\\", "\\\\.\\Q:", "\\\\.\\A:", "\\\\.\\PhysicalDrive0", "\\\\.\\physicaldrive0", "\\\\.\\PhysicalDrive9", "\\\\.\\C"];
const ACCESSES: [u32; 5] = [0, 0x0002_0000, 0x80, 0x8000_0000, 0xC000_0000];

fn handle_word(handle: Option<u64>) -> &'static str {
    if handle.is_some() { "handle" } else { "fail" }
}

fn opens(p: &mut Process, out: &mut String) {
    for path in PATHS {
        for access in ACCESSES {
            for disposition in 1..=5 {
                let (handle, error) = p.open(path, access, 3, disposition, 0);
                writeln!(out, " open {path} access {access:08x} share 3 disposition {disposition} -> {} err {error}", handle_word(handle)).unwrap();
                if let Some(handle) = handle {
                    p.call("CloseHandle", &[handle]);
                }
            }
        }
    }
    for access in &ACCESSES[..4] {
        for (share, flags, tail) in [(0, 0, "share 0 disposition 3"), (3, 0x0200_0000, "share 3 disposition 3 backup")] {
            let (handle, error) = p.open("\\\\.\\C:", *access, share, 3, flags);
            writeln!(out, " open \\\\.\\C: access {access:08x} {tail} -> {} err {error}", handle_word(handle)).unwrap();
            if let Some(handle) = handle {
                p.call("CloseHandle", &[handle]);
            }
        }
    }
}

/// One DeviceIoControl, printed as the probe prints it.
fn ioctl(p: &mut Process, out: &mut String, h: u64, name: &str, code: u32, input: &[u8], size: u32) {
    p.m.write_bytes(OUT, &[0xCC; 1024]).unwrap();
    p.m.write_u32(GOT, UNTOUCHED).unwrap();
    if !input.is_empty() {
        p.m.write_bytes(INPUT, input).unwrap();
    }
    let in_at = if input.is_empty() { 0 } else { u64::from(INPUT) };
    let out_at = if size == 0 { 0 } else { u64::from(OUT) };
    let (ok, error) = p.call("DeviceIoControl", &[h, u64::from(code), in_at, input.len() as u64, out_at, u64::from(size), u64::from(GOT), 0]);
    let got = p.m.read_u32(GOT).unwrap();
    write!(out, "  ioctl {name} out {size} -> {ok} err {} got {}", if ok != 0 { 0 } else { error }, if got == UNTOUCHED { "untouched".to_string() } else { got.to_string() }).unwrap();
    let nonzero = |v: u64| if v != 0 { "nonzero" } else { "0" };
    if ok != 0 {
        use crate::win32::ipc::volume::*;
        match code {
            IOCTL_STORAGE_GET_DEVICE_NUMBER => write!(out, " type {} number {} partition {}", p.u32(0), p.u32(4), p.u32(8)).unwrap(),
            IOCTL_DISK_GET_DRIVE_GEOMETRY => write!(out, " media {} cylinders {} tracks/cyl {} sectors/track {} bytes/sector {}", p.u32(8), nonzero(p.u64(0)), p.u32(12), p.u32(16), p.u32(20)).unwrap(),
            IOCTL_DISK_GET_DRIVE_GEOMETRY_EX => write!(out, " media {} tracks/cyl {} sectors/track {} bytes/sector {} size {}", p.u32(8), p.u32(12), p.u32(16), p.u32(20), nonzero(p.u64(24))).unwrap(),
            IOCTL_DISK_GET_LENGTH_INFO => write!(out, " length {}", nonzero(p.u64(0))).unwrap(),
            FSCTL_GET_NTFS_VOLUME_DATA => {
                write!(out, " bytes/sector {} bytes/cluster {} bytes/record {} clusters/record {}", p.u32(40), p.u32(44), p.u32(48), p.u32(52)).unwrap();
                if got >= 128 {
                    let version = p.u32(100);
                    write!(out, " extended size {} version {}.{}", p.u32(96), version & 0xFFFF, version >> 16).unwrap();
                }
            }
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS => write!(out, " extents {} disk {}", p.u32(0), p.u32(8)).unwrap(),
            IOCTL_DISK_GET_PARTITION_INFO_EX => write!(out, " style {} number {} length {}", p.u32(0), p.u32(24), nonzero(p.u64(16))).unwrap(),
            IOCTL_STORAGE_QUERY_PROPERTY => {
                let bytes = p.u32(8).to_le_bytes();
                write!(out, " version {} size {} type {} removable {} bus {}", p.u32(0), p.u32(4), bytes[0], bytes[2], p.u32(28)).unwrap();
            }
            IOCTL_STORAGE_GET_HOTPLUG_INFO => {
                let bytes = p.u32(4).to_le_bytes();
                write!(out, " size {} media-removable {} media-hotplug {} device-hotplug {}", p.u32(0), bytes[0], bytes[1], bytes[2]).unwrap();
            }
            _ => {}
        }
    }
    out.push('\n');
}

fn queries(p: &mut Process, out: &mut String, path: &str, access: u32) {
    use crate::win32::ipc::volume::*;
    let (handle, error) = p.open(path, access, 3, 3, 0);
    writeln!(out, " handle {path} access {access:08x} -> {} err {error}", handle_word(handle)).unwrap();
    let Some(h) = handle else { return };
    let (kind, error) = p.call("GetFileType", &[h]);
    writeln!(out, "  GetFileType {kind} err {error}").unwrap();
    let (ok, error) = p.call("GetFileInformationByHandle", &[h, u64::from(OUT)]);
    writeln!(out, "  GetFileInformationByHandle {ok} err {}", if ok != 0 { 0 } else { error }).unwrap();
    p.m.write_u32(GOT, UNTOUCHED).unwrap();
    let (low, error) = p.call("GetFileSize", &[h, u64::from(GOT)]);
    let high = p.m.read_u32(GOT).unwrap();
    let low = match low as u32 {
        u32::MAX => "INVALID",
        0 => "0",
        _ => "nonzero",
    };
    writeln!(out, "  GetFileSize {low} high {} err {error}", if high == UNTOUCHED { "untouched" } else if high != 0 { "nonzero" } else { "0" }).unwrap();
    let (label, system) = (STRINGS, STRINGS + 0x200);
    p.m.write_bytes(label, &[0; 4]).unwrap();
    p.m.write_bytes(system, &[0; 4]).unwrap();
    for at in [OUT, OUT + 4, OUT + 8] {
        p.m.write_u32(at, 0).unwrap();
    }
    let (ok, error) = p.call("GetVolumeInformationByHandleW", &[h, u64::from(label), 64, u64::from(OUT), u64::from(OUT + 4), u64::from(OUT + 8), u64::from(system), 64]);
    let fs = p.wide(system);
    writeln!(out, "  GetVolumeInformationByHandleW {ok} err {} fs \"{fs}\" component {} flags {:08x}", if ok != 0 { 0 } else { error }, p.u32(4), p.u32(8)).unwrap();
    let (n, error) = p.call("GetFinalPathNameByHandleW", &[h, u64::from(STRINGS), 260, 0]);
    writeln!(out, "  GetFinalPathNameByHandleW {n} err {} \"{}\"", if n != 0 { 0 } else { error }, if n != 0 { "(path)" } else { "" }).unwrap();
    ioctl(p, out, h, "IOCTL_STORAGE_CHECK_VERIFY", IOCTL_STORAGE_CHECK_VERIFY, &[], 0);
    ioctl(p, out, h, "IOCTL_STORAGE_CHECK_VERIFY2", IOCTL_STORAGE_CHECK_VERIFY2, &[], 0);
    ioctl(p, out, h, "IOCTL_DISK_CHECK_VERIFY", IOCTL_DISK_CHECK_VERIFY, &[], 0);
    ioctl(p, out, h, "IOCTL_STORAGE_GET_DEVICE_NUMBER", IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], 12);
    ioctl(p, out, h, "IOCTL_STORAGE_GET_DEVICE_NUMBER", IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], 4);
    ioctl(p, out, h, "IOCTL_DISK_GET_DRIVE_GEOMETRY", IOCTL_DISK_GET_DRIVE_GEOMETRY, &[], 24);
    ioctl(p, out, h, "IOCTL_DISK_GET_DRIVE_GEOMETRY", IOCTL_DISK_GET_DRIVE_GEOMETRY, &[], 4);
    ioctl(p, out, h, "IOCTL_DISK_GET_DRIVE_GEOMETRY_EX", IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256);
    ioctl(p, out, h, "IOCTL_DISK_GET_LENGTH_INFO", IOCTL_DISK_GET_LENGTH_INFO, &[], 8);
    ioctl(p, out, h, "IOCTL_DISK_GET_PARTITION_INFO_EX", IOCTL_DISK_GET_PARTITION_INFO_EX, &[], 144);
    ioctl(p, out, h, "IOCTL_DISK_IS_WRITABLE", IOCTL_DISK_IS_WRITABLE, &[], 0);
    ioctl(p, out, h, "IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS", IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], 32);
    ioctl(p, out, h, "IOCTL_STORAGE_GET_HOTPLUG_INFO", IOCTL_STORAGE_GET_HOTPLUG_INFO, &[], 8);
    // STORAGE_PROPERTY_QUERY: StorageDeviceProperty, PropertyStandardQuery.
    ioctl(p, out, h, "IOCTL_STORAGE_QUERY_PROPERTY", IOCTL_STORAGE_QUERY_PROPERTY, &[0; 12], 1024);
    ioctl(p, out, h, "FSCTL_IS_VOLUME_MOUNTED", FSCTL_IS_VOLUME_MOUNTED, &[], 0);
    ioctl(p, out, h, "FSCTL_GET_NTFS_VOLUME_DATA", FSCTL_GET_NTFS_VOLUME_DATA, &[], 96);
    ioctl(p, out, h, "FSCTL_GET_NTFS_VOLUME_DATA", FSCTL_GET_NTFS_VOLUME_DATA, &[], 128);
    ioctl(p, out, h, "FSCTL_GET_NTFS_VOLUME_DATA", FSCTL_GET_NTFS_VOLUME_DATA, &[], 4);
    ioctl(p, out, h, "unknown 0x00090FFC", 0x0009_0FFC, &[], 0);
    for size in [512u32, 100] {
        p.m.write_u32(GOT, UNTOUCHED).unwrap();
        let (ok, error) = p.call("ReadFile", &[h, u64::from(OUT), u64::from(size), u64::from(GOT), 0]);
        let got = p.m.read_u32(GOT).unwrap();
        writeln!(out, "  ReadFile {size} -> {ok} err {} got {got} oem \"\"", if ok != 0 { 0 } else { error }).unwrap();
    }
    p.call("CloseHandle", &[h]);
}

fn run(p: &mut Process, out: &mut String, who: &str, administrator: bool) {
    writeln!(out, "{who}: administrator {}", u8::from(administrator)).unwrap();
    opens(p, out);
    for access in [0, 0x0002_0000, 0x80, 0x8000_0000] {
        queries(p, out, "\\\\.\\C:", access);
    }
    for access in [0, 0x8000_0000] {
        queries(p, out, "\\\\.\\PhysicalDrive0", access);
    }
    attributes(p, out);
}

/// GetFileAttributesW of the device paths (and `C:\c:`, the file the
/// open used to make).
fn attributes(p: &mut Process, out: &mut String) {
    for path in ["\\\\.\\C:", "\\\\.\\C:\\", "\\\\.\\Q:", "\\\\.\\PhysicalDrive0", "C:\\c:"] {
        p.m.write_bytes(NAME, &guest_string("W", path)).unwrap();
        let (value, error) = p.call("GetFileAttributesW", &[u64::from(NAME)]);
        let value = value as u32;
        writeln!(out, " GetFileAttributesW {path} -> {value:08x} err {}", if value == u32::MAX { error } else { 0 }).unwrap();
    }
}

/// What Windows printed, with what OTW answers of its own in place of the
/// runner's disk: C: is OTW's first partition, its disk a virtual one, its
/// file system FAT32 (`crt::drive_file_system`: no NTFS volume data), and
/// no sector is read.
fn expected() -> String {
    let read = "  ReadFile 512 -> 0 err 5 got 0 oem \"\"";
    let no_ntfs = |size: u32| format!("  ioctl FSCTL_GET_NTFS_VOLUME_DATA out {size} -> 0 err 1 got untouched");
    let mut text: String = WINDOWS.lines().map(|l| format!("{l}\n")).collect();
    for (from, to) in [
        ("type 7 number 0 partition 3".to_string(), "type 7 number 0 partition 1".to_string()),
        ("style 1 number 3".into(), "style 1 number 1".into()),
        ("got 396 version 40 size 396 type 0 removable 0 bus 17".into(), "got 61 version 40 size 61 type 0 removable 0 bus 14".into()),
        ("fs \"NTFS\" component 255 flags 03e72eff".into(), "fs \"FAT32\" component 255 flags 0000001f".into()),
        ("  ioctl FSCTL_GET_NTFS_VOLUME_DATA out 96 -> 1 err 0 got 96 bytes/sector 512 bytes/cluster 4096 bytes/record 1024 clusters/record 0".into(), no_ntfs(96)),
        ("  ioctl FSCTL_GET_NTFS_VOLUME_DATA out 128 -> 1 err 0 got 128 bytes/sector 512 bytes/cluster 4096 bytes/record 1024 clusters/record 0 extended size 32 version 3.1".into(), no_ntfs(128)),
        ("  ReadFile 512 -> 1 err 0 got 512 oem \"NTFS    \"".into(), read.into()),
        ("  ReadFile 512 -> 1 err 0 got 512 oem \"\"".into(), read.into()),
        // (A FAT32 drive's root has the directory attribute alone, NTFS's
        // also hidden and system.)
        (" GetFileAttributesW \\\\.\\C:\\ -> 00000016 err 0".into(), " GetFileAttributesW \\\\.\\C:\\ -> 00000010 err 0".into()),
    ] {
        assert!(text.contains(&from), "{from}");
        text = text.replace(&from, &to);
    }
    // (The NTFS volume's too-small buffer: FAT32 has no such data.)
    let small = "  ioctl FSCTL_GET_NTFS_VOLUME_DATA out 128 -> 0 err 1 got untouched\n  ioctl FSCTL_GET_NTFS_VOLUME_DATA out 4 -> 0 err 122 got untouched";
    assert!(text.contains(small));
    text.replace(small, "  ioctl FSCTL_GET_NTFS_VOLUME_DATA out 128 -> 0 err 1 got untouched\n  ioctl FSCTL_GET_NTFS_VOLUME_DATA out 4 -> 0 err 1 got untouched")
}

/// Every open the probe made, and what each handle answered, for an
/// elevated administrator and for the same token not elevated, as Windows
/// does; nothing is made on the drive. 32- and 64-bit alike.
#[test]
fn volumes_and_the_disk_open_and_answer_as_on_windows() {
    let expected = expected();
    for x64 in [false, true] {
        let drive = crate::win32::crt::TestDir::drive(if x64 { "vol1990w" } else { "vol1990n" });
        let mut out = String::new();
        let mut p = Process::new(x64, true);
        run(&mut p, &mut out, "elevated", true);
        let mut p = Process::new(x64, false);
        run(&mut p, &mut out, "unprivileged", false);
        for (line, (ours, windows)) in out.lines().zip(expected.lines()).enumerate() {
            assert_eq!(ours, windows, "x64 {x64}, line {}", line + 1);
        }
        assert_eq!(out.lines().count(), expected.lines().count(), "x64 {x64}");
        let made: Vec<_> = std::fs::read_dir(&*drive).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(made.is_empty(), "x64 {x64}: {made:?}");
    }
}

/// Total Commander's open of its drive list, by CreateFileA too: a
/// volume handle, no file "c:" in the drive's root (#1990).
#[test]
fn total_commanders_open_of_c_makes_no_file() {
    for x64 in [false, true] {
        let drive = crate::win32::crt::TestDir::drive(if x64 { "vol1990tcw" } else { "vol1990tcn" });
        let mut p = Process::new(x64, false);
        p.m.write_bytes(NAME, b"\\\\.\\c:\0").unwrap();
        let (handle, error) = p.call("CreateFileA", &[u64::from(NAME), 0x0002_0000, 3, 0, 4, 0x80, 0]);
        assert_ne!(handle, p.invalid(), "x64 {x64}");
        assert_eq!(error, 0);
        assert_eq!(p.call("GetFileType", &[handle]).0, 1);
        assert_eq!(p.call("CloseHandle", &[handle]).0, 1);
        p.m.write_bytes(NAME, b"\\\\.\\A:\0").unwrap();
        assert_eq!(p.call("CreateFileA", &[u64::from(NAME), 0, 3, 0, 3, 0, 0]), (p.invalid(), 2), "x64 {x64}");
        assert!(!drive.join("c:").exists() && std::fs::read_dir(&*drive).unwrap().next().is_none(), "x64 {x64}");
    }
}

#[test]
fn device_paths_name_volumes_and_the_disk() {
    let drives = [b'C', b'D'];
    let volume = |l| Some(Named::Device(Device::Volume(l)));
    for (path, named_as) in [
        ("\\\\.\\C:", volume(b'C')),
        ("\\\\?\\d:", volume(b'D')),
        ("\\\\.\\E:", Some(Named::Missing)),
        ("\\\\.\\C:\\", Some(Named::Root)),
        ("\\\\.\\C", Some(Named::Missing)),
        ("\\\\.\\PhysicalDrive0", Some(Named::Device(Device::Disk(0)))),
        ("\\\\.\\PHYSICALDRIVE0", Some(Named::Device(Device::Disk(0)))),
        ("\\\\.\\PhysicalDrive1", Some(Named::Missing)),
        ("\\\\.\\PhysicalDrive", None),
        ("\\\\.\\pipe\\x", None),
        ("\\\\.\\C:\\x.txt", None),
        ("\\\\.\\E:\\", None),
        ("C:", None),
        ("\\\\server\\share", None),
    ] {
        assert_eq!(named(path, &drives), named_as, "{path}");
    }
}

/// The drives as one disk's partitions: from 1 MiB, each from a whole
/// MiB, numbered by letter as `crt::volume_device` numbers them; the
/// disk's geometry, extents and partition as the handles give them.
#[test]
fn the_drives_are_one_disks_partitions() {
    let disk = Disk::of(&[(b'C', 10 << 20), (b'E', (3 << 20) + 700)]);
    assert_eq!(disk.volumes, [(b'C', Place { start: 1 << 20, length: 10 << 20, number: 1 }), (b'E', Place { start: 11 << 20, length: (3 << 20) + 512, number: 3 })]);
    assert_eq!(disk.size, 16 << 20);
    let extents = control(Device::Volume(b'E'), false, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], 32, &disk, "FAT32").unwrap();
    assert_eq!(extents[..4], 1u32.to_le_bytes());
    assert_eq!(extents[16..24], (11u64 << 20).to_le_bytes());
    let number = control(Device::Volume(b'E'), false, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], 12, &disk, "FAT32").unwrap();
    assert_eq!(number, [7, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0]);
    let geometry = control(Device::Disk(0), false, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256, &disk, "").unwrap();
    assert_eq!(geometry.len(), 112);
    assert_eq!(geometry[24..32], (16u64 << 20).to_le_bytes());
    assert_eq!(control(Device::Disk(0), false, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 40, &disk, "").unwrap().len(), 32);
    let partition = control(Device::Disk(0), false, IOCTL_DISK_GET_PARTITION_INFO_EX, &[], 144, &disk, "").unwrap();
    assert_eq!(partition[16..24], (16u64 << 20).to_le_bytes());
    assert_eq!(control(Device::Disk(0), false, IOCTL_DISK_GET_PARTITION_INFO_EX, &[], 100, &disk, ""), Err(ERROR_INSUFFICIENT_BUFFER));
}

/// FSCTL_GET_NTFS_VOLUME_DATA of an NTFS volume opened to read, as
/// Windows answered its own (vol1990.c): 96 bytes, 128 with the extended
/// data 3.1 where there is room, too small ERROR_INSUFFICIENT_BUFFER;
/// without read access ERROR_INVALID_FUNCTION.
#[test]
fn an_ntfs_volume_gives_its_volume_data() {
    let disk = Disk::of(&[(b'C', 1 << 30)]);
    let ask = |data, room| control(Device::Volume(b'C'), data, FSCTL_GET_NTFS_VOLUME_DATA, &[], room, &disk, "NTFS");
    let u32_at = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let small = ask(true, 96).unwrap();
    assert_eq!(small.len(), 96);
    assert!(WINDOWS.contains("FSCTL_GET_NTFS_VOLUME_DATA out 96 -> 1 err 0 got 96 bytes/sector 512 bytes/cluster 4096 bytes/record 1024 clusters/record 0\n"));
    assert_eq!([u32_at(&small, 40), u32_at(&small, 44), u32_at(&small, 48), u32_at(&small, 52)], [512, 4096, 1024, 0]);
    let whole = ask(true, 4096).unwrap();
    assert_eq!(whole.len(), 128);
    assert!(WINDOWS.contains("got 128 bytes/sector 512 bytes/cluster 4096 bytes/record 1024 clusters/record 0 extended size 32 version 3.1\n"));
    assert_eq!([u32_at(&whole, 96), u32_at(&whole, 100)], [32, 3 | 1 << 16]);
    assert!(WINDOWS.contains("FSCTL_GET_NTFS_VOLUME_DATA out 4 -> 0 err 122 got untouched"));
    assert_eq!(ask(true, 4), Err(ERROR_INSUFFICIENT_BUFFER));
    assert_eq!(ask(false, 128), Err(ERROR_INVALID_FUNCTION));
    assert_eq!(control(Device::Disk(0), true, FSCTL_GET_NTFS_VOLUME_DATA, &[], 128, &disk, ""), Err(ERROR_INVALID_PARAMETER));
}

const WINDOWS_2014: &str = include_str!("../testdata/vol2014-windows.txt");
const FIND: u32 = 0x0004_0000;

/// What a find call (`FindFirstFileW`, `A`, `ExW`) of `path` answers, as
/// the probe printed it.
fn found(p: &mut Process, func: &str, path: &str, full: bool) -> String {
    let wide = func.ends_with('W');
    p.m.write_bytes(NAME, &guest_string(if wide { "W" } else { "A" }, path)).unwrap();
    p.m.write_bytes(FIND, &[0xCC; 600]).unwrap();
    let mut args = vec![u64::from(NAME), u64::from(FIND)];
    if func.contains("Ex") {
        args = vec![u64::from(NAME), 0, u64::from(FIND), 0, 0, 0];
    }
    let (handle, error) = p.call(func, &args);
    if handle == p.invalid() {
        let data = if func == "FindFirstFileW" { if p.m.read_u32(FIND).unwrap() == 0xCCCC_CCCC { " data untouched" } else { " data changed" } } else { "" };
        return format!("fail err {error}{data}");
    }
    let attributes = p.m.read_u32(FIND).unwrap();
    let name = if wide { String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut p.m, FIND + 44)) } else { String::from_utf8_lossy(&crate::win32::read_cstr(&mut p.m, FIND + 44)).into_owned() };
    p.call("FindClose", &[handle]);
    // (What a folder lists first is the drive's own.)
    // (The probe printed no error of a find: the last error is not set.)
    if full { format!("handle err 0 attrs {attributes:08x} name \"{name}\"") } else { "handle err 0".to_string() }
}

/// GetFileAttributes(A, W, ExW) and FindFirstFile(A, W, ExW) of the
/// volume, its root, the disk, `NUL`, `CON`, a device and a drive that
/// are not there, as Windows answered them for either caller, 32- and
/// 64-bit: failures with the error and the data untouched.
#[test]
fn device_paths_answer_attribute_and_find_calls_as_on_windows() {
    for x64 in [false, true] {
        let drive = crate::win32::crt::TestDir::drive(if x64 { "vol2014w" } else { "vol2014n" });
        // (Spelled as the registry's folder, or there may be two, #2248.)
        std::fs::create_dir_all(drive.join("WINDOWS")).unwrap();
        std::fs::write(drive.join("WINDOWS").join("win.ini"), b"; for 16-bit app support\r\n").unwrap();
        let mut processes = [("elevated", Process::new(x64, true)), ("unprivileged", Process::new(x64, false))];
        let mut who = 0;
        let mut replayed = 0;
        for line in WINDOWS_2014.lines() {
            if line.starts_with("unprivileged:") {
                who = 1;
            }
            let Some(rest) = line.strip_prefix(" dev ") else { continue };
            let (path, tail) = rest.split_once(' ').unwrap();
            let (func, windows) = tail.split_once(" -> ").unwrap();
            let p = &mut processes[who].1;
            let ours = if func.starts_with("GetFileAttributesEx") {
                p.m.write_bytes(NAME, &guest_string("W", path)).unwrap();
                p.m.write_bytes(OUT, &[0xCC; 40]).unwrap();
                let (ok, error) = p.call(func, &[u64::from(NAME), 0, u64::from(OUT)]);
                let (attributes, size) = (p.u32(0), p.u32(32));
                let tail = if ok != 0 { format!(" attrs {attributes:08x}") } else { format!(" attrs {attributes:08x} size {}", if size == 0xCCCC_CCCC { "untouched" } else { "changed" }) };
                format!("{ok} err {}{tail}", if ok != 0 { 0 } else { error })
            } else if func.starts_with("GetFileAttributes") {
                p.m.write_bytes(NAME, &guest_string(if func.ends_with('W') { "W" } else { "A" }, path)).unwrap();
                let (value, error) = p.call(func, &[u64::from(NAME)]);
                let value = value as u32;
                format!("{value:08x} err {}", if value == u32::MAX { error } else { 0 })
            } else {
                found(p, func, path, !path.contains('*') && windows.starts_with("handle"))
            };
            // (Of a success the attributes, not the size the probe saw of
            // the runner's disk, nor the first of a root's entries.)
            let same = |text: &str| -> String {
                // (A FAT32 drive's root: the directory attribute alone.)
                let text = if path.ends_with(":\\") { text.replace("00000016", "00000010") } else { text.to_string() };
                // (OTW's drives spell the folder `WINDOWS`.)
                let text = text.split(" size ").next().unwrap().replace("name \"Windows\"", "name \"WINDOWS\"");
                if text.starts_with("handle") && path.contains('*') { text.split(" attrs").next().unwrap().to_string() } else { text }
            };
            assert_eq!(same(&ours), same(windows), "x64 {x64} {}: {line}", processes[who].0);
            replayed += 1;
        }
        assert_eq!(replayed, 372, "every line replayed");
    }
}

const WINDOWS_2035: &str = include_str!("../testdata/vol2035-windows.txt");

/// `NUL`, `CON` and `C:\nul` found as a file by FindFirstFileW (#2035,
/// `vol1990.c find2035`, run 51695504932, x86 and x64 and either caller
/// the same): the archive attribute, no size, no times, no reserved words,
/// the name as typed past the last `\`, no short name; FindNextFileW
/// ERROR_NO_MORE_FILES; FindClose succeeds, twice.
#[test]
fn a_device_found_as_a_file_has_nothing_but_its_name_and_attribute() {
    for x64 in [false, true] {
        let mut p = Process::new(x64, true);
        let mut checked = 0;
        for name in WINDOWS_2035.lines().filter_map(|l| l.strip_prefix(" find ")?.split_once(" -> ").map(|(name, _)| name)).filter(|name| !name.contains(' ')) {
            p.m.write_bytes(NAME, &guest_string("W", name)).unwrap();
            p.m.write_bytes(FIND, &[0xCC; 600]).unwrap();
            let (handle, _) = p.call("FindFirstFileW", &[u64::from(NAME), u64::from(FIND)]);
            assert_ne!(handle, p.invalid(), "{name}");
            let word = |p: &mut Process, at: u32| p.m.read_u32(FIND + at).unwrap();
            let times = [4, 12, 20].map(|at| u32::from(word(&mut p, at) != 0 || word(&mut p, at + 4) != 0));
            let text = |p: &mut Process, at: u32| String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut p.m, FIND + at));
            let ours = [
                format!(" find {name} -> handle attrs {:08x} size {}:{} times {} {} {} reserved {:x}:{:x} name \"{}\" alt \"{}\"", word(&mut p, 0), word(&mut p, 28), word(&mut p, 32), times[0], times[1], times[2], word(&mut p, 36), word(&mut p, 40), text(&mut p, 44), text(&mut p, 564)),
                { let (next, error) = p.call("FindNextFileW", &[handle, u64::from(FIND)]); format!(" find {name} FindNextFileW -> {} err {error}", next as u32) },
                { let (closed, error) = p.call("FindClose", &[handle]); format!(" find {name} FindClose -> {} err {}", closed as u32, if closed != 0 { 0 } else { error }) },
                { let (closed, error) = p.call("FindClose", &[handle]); format!(" find {name} FindClose again -> {} err {}", closed as u32, if closed != 0 { 0 } else { error }) },
            ];
            let windows: Vec<&str> = WINDOWS_2035.lines().filter(|l| l.starts_with(&format!(" find {name} "))).collect();
            assert_eq!(&windows[..4], ours.iter().map(String::as_str).collect::<Vec<_>>(), "x64 {x64}");
            checked += 1;
        }
        assert_eq!(checked, 10, "x64 {x64}: two callers' five names");
    }
}
