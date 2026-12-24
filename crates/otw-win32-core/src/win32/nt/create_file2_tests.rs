//! Tests of CreateFile2: CreateFileW with its flags and attributes given
//! apart, in a CREATEFILE2_EXTENDED_PARAMETERS (#1239).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::{wide, Sparse}, ApiContext, GuestMemory};

const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x20;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
const SECURITY_SQOS_PRESENT: u32 = 0x0010_0000;
const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const DELETE: u32 = 0x0001_0000;
const SHARE_ALL: u32 = 7;
const CREATE_NEW: u32 = 1;
const OPEN_EXISTING: u32 = 3;
const INVALID: u32 = u32::MAX;

/// A CREATEFILE2_EXTENDED_PARAMETERS as a process of `ptr_size` lays it
/// out: dwSize, dwFileAttributes, dwFileFlags, dwSecurityQosFlags,
/// lpSecurityAttributes, hTemplateFile.
fn extended(ptr_size: u32, attributes: u32, flags: u32, qos: u32, security: u64, template: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&(16 + 2 * ptr_size).to_le_bytes());
    for dword in [attributes, flags, qos] {
        bytes.extend_from_slice(&dword.to_le_bytes());
    }
    for pointer in [security, template] {
        bytes.extend_from_slice(&pointer.to_le_bytes()[..ptr_size as usize]);
    }
    bytes
}

/// Each field reaches CreateFileW where it takes it, from both layouts
/// (the template is at 20 in a 32-bit process, at 24 in a 64-bit one);
/// no structure gives CreateFileW none of them.
#[test]
fn extended_parameters_are_create_file_w_s_flags_security_and_template() {
    for ptr_size in [4, 8] {
        let mut m = Sparse::new(ptr_size);
        const AT: u32 = 0x4000;
        let flags = FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_BACKUP_SEMANTICS;
        let qos = SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
        m.write_bytes(AT, &extended(ptr_size, FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_TEMPORARY, flags, qos, 0x5000, 0x0070_0010)).unwrap();
        let expected = [FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_TEMPORARY | flags | qos, 0x5000, 0x0070_0010].map(u64::from);
        assert_eq!(super::create_file2_extended(&mut m, u64::from(AT)), expected, "{ptr_size}-byte pointers");
        // Flags alone, attributes alone.
        m.write_bytes(AT, &extended(ptr_size, 0, FILE_FLAG_OVERLAPPED, 0, 0, 0)).unwrap();
        assert_eq!(super::create_file2_extended(&mut m, u64::from(AT)), [FILE_FLAG_OVERLAPPED, 0, 0].map(u64::from));
        m.write_bytes(AT, &extended(ptr_size, FILE_ATTRIBUTE_NORMAL, 0, 0, 0, 0)).unwrap();
        assert_eq!(super::create_file2_extended(&mut m, u64::from(AT)), [FILE_ATTRIBUTE_NORMAL, 0, 0].map(u64::from));
        assert_eq!(super::create_file2_extended(&mut m, 0), [0, 0, 0], "no structure");
    }
}

/// A 32-bit or 64-bit process calling CreateFileW and CreateFile2.
struct Guest {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    next: u32,
}

impl Guest {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, next: 0x1_0000 }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn place(&mut self, bytes: &[u8]) -> u32 {
        let at = self.next;
        self.next += (bytes.len() as u32 + 16) & !15;
        self.m.write_bytes(at, bytes).unwrap();
        at
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// What a file `open` opened does: whether it opened and its error,
    /// a ReadFile of it given an OVERLAPPED (its result, error and count),
    /// the file's attributes while it is open, and whether it is there
    /// once the handle is closed.
    fn observe(&mut self, path: &str, open: impl FnOnce(&mut Self, u32) -> u32) -> Vec<u32> {
        let name = self.place(&wide(path));
        self.ctx.shared.borrow_mut().last_error = 0;
        let handle = open(self, name);
        let mut seen = vec![u32::from(handle != INVALID), self.error()];
        if handle != INVALID {
            let buffer = self.place(&[0; 16]);
            let count = self.place(&[0; 8]);
            let overlapped = self.place(&[0; 32]);
            self.ctx.shared.borrow_mut().last_error = 0;
            let read = self.call("KERNEL32.dll", "ReadFile", &[handle, buffer, 5, count, overlapped]);
            seen.extend([read, if read == 0 { self.error() } else { 0 }, self.m.read_u32(count).unwrap()]);
            seen.push(self.call("KERNEL32.dll", "GetFileAttributesW", &[name]));
            seen.push(self.call("KERNEL32.dll", "CloseHandle", &[handle]));
        }
        seen.push(self.call("KERNEL32.dll", "GetFileAttributesW", &[name]));
        seen
    }
}

/// A file CreateFile2 opens does what the same CreateFileW call does, its
/// flags and attributes given apart (#1239): FILE_FLAG_OVERLAPPED,
/// FILE_FLAG_DELETE_ON_CLOSE, FILE_ATTRIBUTE_* to a new file, the
/// SECURITY_SQOS_* flags, and no structure at all, in 32-bit and 64-bit
/// processes.
#[test]
fn create_file2_opens_as_create_file_w_with_the_flags_together() {
    for x64 in [false, true] {
        let drive = crate::win32::crt::TestDir::drive(&format!("create-file2-{}", if x64 { 64 } else { 32 }));
        let mut guest = Guest::new(x64);
        let ptr_size = if x64 { 8 } else { 4 };
        // (access, disposition, attributes, flags, QoS flags, a structure)
        let cases: &[(u32, u32, u32, u32, u32, bool)] = &[
            (GENERIC_READ, OPEN_EXISTING, 0, FILE_FLAG_OVERLAPPED, 0, true),
            (GENERIC_READ | DELETE, OPEN_EXISTING, 0, FILE_FLAG_DELETE_ON_CLOSE, 0, true),
            (GENERIC_READ | GENERIC_WRITE, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_SEQUENTIAL_SCAN, SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, true),
            (GENERIC_READ | GENERIC_WRITE, CREATE_NEW, FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_ARCHIVE, 0, 0, true),
            (GENERIC_READ | GENERIC_WRITE, CREATE_NEW, FILE_ATTRIBUTE_READONLY, FILE_FLAG_OVERLAPPED, 0, true),
            (GENERIC_READ | GENERIC_WRITE, CREATE_NEW, FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE, 0, true),
            (GENERIC_READ, OPEN_EXISTING, 0, 0, 0, false),
            (GENERIC_READ, CREATE_NEW, 0, 0, 0, false),
        ];
        for (n, &(access, disposition, attributes, flags, qos, given)) in cases.iter().enumerate() {
            // An existing file to open, and to fail CREATE_NEW on as well.
            let (by_w, by_2) = (format!("w{n}.txt"), format!("two{n}.txt"));
            if disposition == OPEN_EXISTING {
                for name in [&by_w, &by_2] {
                    ::std::fs::write(drive.join(name), b"hello").unwrap();
                }
            }
            let together = attributes | flags | qos;
            let w = guest.observe(&format!("C:\\{by_w}"), |g, name| g.call("KERNEL32.dll", "CreateFileW", &[name, access, SHARE_ALL, 0, disposition, together, 0]));
            let parameters = if given { guest.place(&extended(ptr_size, attributes, flags, qos, 0, 0)) } else { 0 };
            let two = guest.observe(&format!("C:\\{by_2}"), |g, name| g.call("api-ms-win-core-file-l1-2-0.dll", "CreateFile2", &[name, access, SHARE_ALL, disposition, parameters]));
            assert_eq!(two, w, "case {n} ({ptr_size}-byte pointers): CreateFile2 as CreateFileW with {together:#x}");
            assert_eq!(w[0], 1, "case {n}: opened");
            // Again: CREATE_NEW on a file that is there now fails alike.
            if disposition == CREATE_NEW && w.last() != Some(&INVALID) {
                let w = guest.observe(&format!("C:\\{by_w}"), |g, name| g.call("KERNEL32.dll", "CreateFileW", &[name, access, SHARE_ALL, 0, disposition, together, 0]));
                let two = guest.observe(&format!("C:\\{by_2}"), |g, name| g.call("api-ms-win-core-file-l1-2-0.dll", "CreateFile2", &[name, access, SHARE_ALL, disposition, parameters]));
                assert_eq!(two, w, "case {n} again");
                assert_eq!(w[..2], [0, 80], "case {n} again: ERROR_FILE_EXISTS");
            }
        }
    }
}
