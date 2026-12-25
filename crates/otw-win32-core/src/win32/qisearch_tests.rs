//! QISearch (`win32::qisearch`, #2198) replayed against Windows' answers
//! to windows-oracle `nat2198.c`'s `qisearch` section
//! (testdata/nat2198-windows.txt, the x64 run; x86's offsets are half),
//! for 64- and 32-bit callers, by SHLWAPI's ordinal 219 and its name.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

const ORACLE: &str = include_str!("testdata/nat2198-windows.txt");
/// The object: three interface pointers, each to its own vtable.
const OBJECT: u64 = 0x1000;
const VTABLES: u64 = 0x2000;
/// Each vtable's AddRef is its own made-up address.
const ADDREF: u64 = 0x7000;
const IIDS: u64 = 0x3000;
const TABLE: u64 = 0x4000;
const EMPTY: u64 = 0x4800;
const PPV: u64 = 0x5000;

/// Memory that keeps the guest functions called (AddRef).
struct Recording {
    inner: Sparse,
    called: Vec<u64>,
}

impl GuestMemory for Recording {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.inner.ptr_size()
    }
    fn call_guest_at(&mut self, func: u64, _args: &[u64]) -> Option<u64> {
        self.called.push(func);
        Some(2)
    }
}

/// The probe's IID_A .. IID_X (`n` 1 .. 4): Data1-3 all `n * 0x11`,
/// Data4 all `n`.
fn iid(n: u8) -> [u8; 16] {
    let mut bytes = [n; 16];
    bytes[..8].fill(n * 0x11);
    bytes
}

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

struct World {
    ctx: ApiContext,
    m: Recording,
    x64: bool,
}

impl World {
    fn new(x64: bool) -> Self {
        let ptr = if x64 { 8 } else { 4 };
        let mut m = Recording { inner: Sparse::new(ptr), called: Vec::new() };
        let put = |m: &mut Recording, va: u64, value: u64| m.write_bytes(va as u32, &value.to_le_bytes()[..ptr as usize]).unwrap();
        for i in 0..3u64 {
            let vtable = VTABLES + i * 0x100;
            put(&mut m, OBJECT + i * u64::from(ptr), vtable);
            put(&mut m, vtable + u64::from(ptr), ADDREF + i);
        }
        for n in 1..=4u8 {
            m.write_bytes((IIDS + u64::from(n) * 16) as u32, &iid(n)).unwrap();
        }
        m.write_bytes(IIDS as u32, &IID_IUNKNOWN).unwrap();
        // The probe's table: IID_B at one pointer, IID_C at two, the end.
        let entry = u64::from(ptr) * 2;
        put(&mut m, TABLE, IIDS + 2 * 16);
        m.write_u32((TABLE + u64::from(ptr)) as u32, ptr).unwrap();
        put(&mut m, TABLE + entry, IIDS + 3 * 16);
        m.write_u32((TABLE + entry + u64::from(ptr)) as u32, 2 * ptr).unwrap();
        Self { ctx: ApiContext::default(), m, x64 }
    }

    /// QISearch by `import`: the line the probe prints for it.
    fn search(&mut self, import: &ImportName, case: &str, table: u64, riid: u64, ppv: u64) -> String {
        let ptr = self.m.ptr_size() as usize;
        if ppv != 0 {
            self.m.write_bytes(ppv as u32, &0x1234u64.to_le_bytes()[..ptr]).unwrap();
        }
        self.m.called.clear();
        let args = [OBJECT, table, riid, ppv];
        let args = if self.x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.map(|a| a as u32)) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "SHLWAPI.dll", import, &args, 0).expect("QISearch handled");
        let hr = outcome.value;
        let got = if ppv == 0 {
            0x1234
        } else {
            let bytes = self.m.read_bytes(ppv as u32, ptr).unwrap();
            let mut whole = [0u8; 8];
            whole[..ptr].copy_from_slice(&bytes);
            u64::from_le_bytes(whole)
        };
        let shown = match got {
            0 => "ppv null".to_string(),
            0x1234 => "ppv untouched".to_string(),
            v => format!("ppv offset {}", v - OBJECT),
        };
        let addrefs: Vec<String> = (0..3).map(|i| self.m.called.iter().filter(|&&f| f == ADDREF + i).count().to_string()).collect();
        format!("qisearch {case}: hr {hr:#010x} {shown} addrefs {} releases 0", addrefs.join(" "))
    }
}

/// The oracle's line, its offsets halved for a 32-bit process.
fn windows(case: &str, x64: bool) -> String {
    let prefix = format!("qisearch {case}: ");
    let line = ORACLE.lines().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("no {prefix:?} line"));
    if x64 {
        return line.to_string();
    }
    match line.split_once("ppv offset ") {
        Some((head, tail)) => {
            let (n, rest) = tail.split_once(' ').unwrap();
            format!("{head}ppv offset {} {rest}", n.parse::<u64>().unwrap() / 2)
        }
        None => line.to_string(),
    }
}

fn replay(x64: bool, import: ImportName) {
    let mut w = World::new(x64);
    let cases: [(&str, u64, u64, u64); 8] = [
        ("first-listed", TABLE, IIDS + 2 * 16, PPV),
        ("second-listed", TABLE, IIDS + 3 * 16, PPV),
        ("iunknown", TABLE, IIDS, PPV),
        ("unlisted", TABLE, IIDS + 4 * 16, PPV),
        ("unlisted-a", TABLE, IIDS + 16, PPV),
        ("empty-iunknown", EMPTY, IIDS, PPV),
        ("empty-listed", EMPTY, IIDS + 2 * 16, PPV),
        ("null-ppv", TABLE, IIDS + 2 * 16, 0),
    ];
    for (case, table, riid, ppv) in cases {
        assert_eq!(w.search(&import, case, table, riid, ppv), windows(case, x64), "{case}");
    }
}

#[test]
fn qisearch_answers_a_64_bit_caller_as_on_windows_by_its_ordinal() {
    replay(true, ImportName::Ordinal(219));
}

#[test]
fn qisearch_answers_a_64_bit_caller_as_on_windows_by_its_name() {
    replay(true, ImportName::ByName("QISearch".into()));
}

#[test]
fn qisearch_answers_a_32_bit_caller_as_on_windows() {
    replay(false, ImportName::Ordinal(219));
    replay(false, ImportName::ByName("QISearch".into()));
}

#[test]
fn ordinal_219_is_qisearch_on_windows() {
    assert!(ORACLE.contains("qisearch ordinal-219: found, named same"));
    assert_eq!(super::modern::shlwapi_ordinal(219), Some("QISearch"));
}
