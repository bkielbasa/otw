#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{call32, x64, x86, Sparse};
use crate::win32::security::{sid::Sid, Token};
use crate::win32::{ApiContext, GuestMemory};

const MEASURED: &str = include_str!("../../../../otw-win32-core/src/win32/security/testdata/cred1053-windows.txt");

pub(crate) fn alice() -> Token {
    Token::user("alice", Sid::new(5, &[21, 11, 22, 33, 1001]), false, "C:\\Users\\alice", false)
}

pub(crate) fn bob() -> Token {
    Token::user("bob", Sid::new(5, &[21, 11, 22, 33, 1002]), false, "C:\\Users\\bob", false)
}

/// A process of `token`'s, 32- or 64-bit, calling as its imports do.
pub(crate) struct Process {
    pub ctx: ApiContext,
    pub memory: Sparse,
}

impl Process {
    pub fn new(wide: bool, token: Token, pid: u32) -> Self {
        let (ctx, memory) = if wide { x64() } else { x86() };
        ctx.shared.borrow_mut().token = token;
        ctx.shared.borrow_mut().pid = pid;
        Self { ctx, memory }
    }

    pub fn wide(&self) -> bool {
        self.memory.1 == 8
    }

    pub fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        if self.wide() {
            let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
            let import = crate::kernel::pe::ImportName::ByName(name.into());
            let outcome = crate::win32::x64::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
            outcome.wide.unwrap_or(u64::from(outcome.value))
        } else {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            call32(&self.ctx, &mut self.memory, dll, name, &narrow)
        }
    }

    pub fn last_error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    pub fn pointer(&mut self, at: u32) -> u32 {
        super::super::dpapi::pointer(&mut self.memory, at)
    }

    pub fn set_pointer(&mut self, at: u32, value: u32) {
        super::super::dpapi::write_pointer(&mut self.memory, at, value)
    }

    /// A DATA_BLOB at `at` of `bytes` placed at `data`.
    pub fn blob(&mut self, at: u32, data: u32, bytes: &[u8]) {
        let _ = self.memory.write_bytes(data, bytes);
        let _ = self.memory.write_u32(at, bytes.len() as u32);
        let p = self.memory.1;
        self.set_pointer(at + p, data);
    }

    /// The DATA_BLOB at `at`: its size, pointer and bytes.
    pub fn read_blob(&mut self, at: u32) -> (u32, u32, Vec<u8>) {
        let size = self.memory.read_u32(at).unwrap();
        let p = self.memory.1;
        let data = self.pointer(at + p);
        (size, data, self.memory.read_bytes(data, size as usize).unwrap())
    }
}

const IN: u32 = 0x1000;
const ENTROPY: u32 = 0x1040;
const OUT: u32 = 0x1080;
const DESCRIPTION: u32 = 0x10C0;
const PROMPT: u32 = 0x1100;
const TEXT: u32 = 0x1200;
const DATA: u32 = 0x2000;
const SALT: u32 = 0x3000;

fn protect(p: &mut Process, data: &[u8], description: Option<&str>, entropy: Option<&[u8]>, flags: u32) -> Option<Vec<u8>> {
    p.blob(IN, DATA, data);
    if let Some(text) = description {
        let _ = p.memory.write_bytes(TEXT, &crate::win32::nt6::testing::wide(text));
    }
    if let Some(entropy) = entropy {
        p.blob(ENTROPY, SALT, entropy);
    }
    let ok = p.call("crypt32.dll", "CryptProtectData", &[IN.into(), if description.is_some() { TEXT.into() } else { 0 }, if entropy.is_some() { ENTROPY.into() } else { 0 }, 0, 0, flags.into(), OUT.into()]);
    (ok == 1).then(|| p.read_blob(OUT).2)
}

/// CryptUnprotectData: the data and description, or the error with what
/// was left in the out blob and the description pointer.
fn unprotect(p: &mut Process, blob: &[u8], entropy: Option<&[u8]>) -> Result<(Vec<u8>, String), (u32, u32, u32, u32)> {
    p.blob(IN, DATA, blob);
    if let Some(entropy) = entropy {
        p.blob(ENTROPY, SALT, entropy);
    }
    p.blob(OUT, 0, &[]);
    let _ = p.memory.write_u32(OUT, 0xEEEE);
    p.set_pointer(OUT + p.memory.1, 0xEEEE);
    p.set_pointer(DESCRIPTION, 1);
    let ok = p.call("crypt32.dll", "CryptUnprotectData", &[IN.into(), DESCRIPTION.into(), if entropy.is_some() { ENTROPY.into() } else { 0 }, 0, 0, 0, OUT.into()]);
    if ok == 1 {
        let data = p.read_blob(OUT).2;
        let text = p.pointer(DESCRIPTION);
        Ok((data, crate::win32::nt6::testing::read_wide(&mut p.memory, text)))
    } else {
        let size = p.memory.read_u32(OUT).unwrap();
        let w = p.memory.1;
        let data = p.pointer(OUT + w);
        Err((p.last_error(), size, data, p.pointer(DESCRIPTION)))
    }
}

/// #1053: CryptProtectData and CryptUnprotectData from 32- and 64-bit
/// programs: the data and the description back (an empty one for
/// none), its entropy needed; on failure the out blob NULL and empty,
/// the description NULL, as measured.
#[test]
fn protect_and_unprotect_round_trip_in_both_widths() {
    let _drive = TestDir::drive("dpapi-api");
    for wide in [false, true] {
        let mut p = Process::new(wide, alice(), 0x40);
        let blob = protect(&mut p, b"cred1053 secret", Some("cred1053 description"), None, 1).unwrap();
        assert_eq!(&blob[..4], &[1, 0, 0, 0]);
        assert_eq!(unprotect(&mut p, &blob, None), Ok((b"cred1053 secret".to_vec(), "cred1053 description".into())));
        // An empty entropy is none.
        assert_eq!(unprotect(&mut p, &blob, Some(b"")), Ok((b"cred1053 secret".to_vec(), "cred1053 description".into())));
        assert_eq!(unprotect(&mut p, &blob, Some(b"salt")), Err((13, 0, 0, 0)));
        let salted = protect(&mut p, b"cred1053 secret", None, Some(b"salt"), 0).unwrap();
        assert_eq!(unprotect(&mut p, &salted, Some(b"salt")), Ok((b"cred1053 secret".to_vec(), String::new())));
        assert_eq!(unprotect(&mut p, &salted, Some(b"SALT")), Err((13, 0, 0, 0)));
        assert_eq!(unprotect(&mut p, &salted, None), Err((13, 0, 0, 0)));
        // Too short to be read: the description is left alone.
        assert_eq!(unprotect(&mut p, &blob[..20], None), Err((87, 0, 0, 1)));
        assert_eq!(unprotect(&mut p, &[], None).unwrap_err().0, 87);
        // Another user's.
        let mut other = Process::new(wide, bob(), 0x44);
        assert_eq!(unprotect(&mut other, &blob, None), Err((0x8009_000B, 0, 0, 0)));
        let machine = protect(&mut p, b"m", Some("machine"), None, 4).unwrap();
        assert_eq!(unprotect(&mut other, &machine, None), Ok((b"m".to_vec(), "machine".into())));
    }
}

/// The bad arguments measured: no blob in or out, a NULL pbData (a
/// size of 0 with a pointer is data), a prompt with UI forbidden.
#[test]
fn bad_arguments_fail_as_measured() {
    let _drive = TestDir::drive("dpapi-api-bad");
    assert!(MEASURED.contains("protect NULL in: 0 err 0x57") && MEASURED.contains("protect no data: 0 err 0x57"));
    assert!(MEASURED.contains("protect prompt with UI_FORBIDDEN: 0 err 0x52d"));
    for wide in [false, true] {
        let mut p = Process::new(wide, alice(), 0x40);
        let protect_with = |p: &mut Process, args: [u64; 7]| (p.call("crypt32.dll", "CryptProtectData", &args), p.last_error());
        p.blob(IN, DATA, b"x");
        assert_eq!(protect_with(&mut p, [0, 0, 0, 0, 0, 0, OUT.into()]), (0, 87));
        assert_eq!(protect_with(&mut p, [IN.into(), 0, 0, 0, 0, 0, 0]), (0, 87));
        assert_eq!(p.call("crypt32.dll", "CryptUnprotectData", &[0, 0, 0, 0, 0, 0, OUT.into()]), 0);
        assert_eq!(p.last_error(), 87);
        p.blob(IN, 0, &[]);
        assert_eq!(protect_with(&mut p, [IN.into(), 0, 0, 0, 0, 0, OUT.into()]), (0, 87));
        let _ = p.memory.write_u32(IN, 4);
        assert_eq!(protect_with(&mut p, [IN.into(), 0, 0, 0, 0, 0, OUT.into()]), (0, 87));
        p.blob(IN, DATA, &[]);
        assert_eq!(protect_with(&mut p, [IN.into(), 0, 0, 0, 0, 0, OUT.into()]), (1, 0));
        // CRYPTPROTECT_PROMPTSTRUCT { cbSize, PROMPT_ON_PROTECT, ... }.
        let _ = p.memory.write_u32(PROMPT + 4, 2);
        assert_eq!(protect_with(&mut p, [IN.into(), 0, 0, 0, PROMPT.into(), 1, OUT.into()]), (0, 1325));
        let _ = p.memory.write_u32(PROMPT + 4, 0);
        assert_eq!(protect_with(&mut p, [IN.into(), 0, 0, 0, PROMPT.into(), 1, OUT.into()]), (1, 0));
        // Flags not known are let be.
        assert_eq!(protect_with(&mut p, [IN.into(), 0, 0, 0, 0, 0x8000_0000, OUT.into()]), (1, 0));
    }
}

/// CryptProtectMemory and CryptUnprotectMemory as measured: the sizes
/// and scopes taken, the bytes unchanged on failure, a NULL block
/// ERROR_NOACCESS; a SAME_PROCESS block opens only in its process, a
/// SAME_LOGON one in the user's other processes, a CROSS_PROCESS one in
/// anyone's (`cred1053-windows.txt`'s child and other user).
#[test]
fn memory_blocks_are_protected_in_their_scope() {
    for wide in [false, true] {
        let mut p = Process::new(wide, alice(), 0x40);
        for line in MEASURED.lines().filter(|l| l.starts_with("protect memory flags ")) {
            let words: Vec<&str> = line.split(' ').collect();
            let (flags, size) = (words[3].parse::<u64>().unwrap(), words[5].trim_end_matches(':').parse::<usize>().unwrap());
            let original: Vec<u8> = (0..64).collect();
            let _ = p.memory.write_bytes(DATA, &original);
            let ok = p.call("crypt32.dll", "CryptProtectMemory", &[DATA.into(), size as u64, flags]);
            assert_eq!(ok.to_string(), words[6], "{line}");
            let now = p.memory.read_bytes(DATA, 64).unwrap();
            assert_eq!(now[size..], original[size..], "beyond: {line}");
            if ok == 1 {
                assert_ne!(now[..size], original[..size], "{line}");
                assert_eq!(p.call("crypt32.dll", "CryptUnprotectMemory", &[DATA.into(), size as u64, flags]), 1);
                assert_eq!(p.memory.read_bytes(DATA, 64).unwrap(), original);
            } else {
                assert_eq!(p.last_error(), 87);
                assert_eq!(now, original);
            }
        }
        assert_eq!(p.call("crypt32.dll", "CryptProtectMemory", &[0, 16, 0]), 0);
        assert_eq!(p.last_error(), 998);
    }
    // (flags, the user's other process, another user's process): opens?
    let expected = [(0u64, false, false), (1, true, true), (2, true, false)];
    for (flags, in_child, in_other) in expected {
        let block: Vec<u8> = (1..=16).collect();
        let mut first = Process::new(true, alice(), 0x40);
        let _ = first.memory.write_bytes(DATA, &block);
        first.call("crypt32.dll", "CryptProtectMemory", &[DATA.into(), 16, flags]);
        let sealed = first.memory.read_bytes(DATA, 16).unwrap();
        for (mut process, opens) in [(Process::new(false, alice(), 0x48), in_child), (Process::new(true, bob(), 0x4C), in_other)] {
            let _ = process.memory.write_bytes(DATA, &sealed);
            assert_eq!(process.call("crypt32.dll", "CryptUnprotectMemory", &[DATA.into(), 16, flags]), 1);
            assert_eq!(process.memory.read_bytes(DATA, 16).unwrap() == block, opens, "flags {flags}");
        }
    }
    let child = |name: &str| MEASURED.lines().find(|l| l.contains(name)).unwrap().to_string();
    assert_eq!(child("child memory same.mem"), "child memory same.mem: 1 same 0");
    assert_eq!(child("other memory logon.mem"), "other memory logon.mem: 1 same 0");
}
