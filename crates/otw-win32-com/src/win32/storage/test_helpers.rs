//! What the storage tests share: both kinds of program, calls as a program makes them, and streams, storages and STATSTGs read and written through them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::nt6::testing::{call32, x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

pub(super) const S_OK: u64 = 0;
pub(super) const E_INVALIDARG: u64 = 0x8007_0057;
pub(super) const OUT: u64 = 0x100;
pub(super) const COUNT: u64 = 0x180;
pub(super) const BUFFER: u64 = 0x200;

/// Both kinds of program: its context and memory, and whether it is
/// 64-bit.
pub(super) fn programs() -> [(ApiContext, Sparse, bool); 2] {
    let (a, b) = x86();
    let (c, d) = x64();
    [(a, b, false), (c, d, true)]
}

/// `name` called as the program makes the call: a 32-bit one with its
/// 64-bit values by value as two halves on the stack.
pub(super) fn call(ctx: &ApiContext, m: &mut Sparse, x64: bool, dll: &str, name: &str, args: &[u64]) -> u64 {
    if x64 {
        let outcome = crate::win32::x64::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
        return outcome.unwrap_or_else(|| panic!("{name}: not handled")).value.into();
    }
    let split: &[usize] = match name {
        "Stm_Seek" | "Stm_SetSize" | "Lkb_SetSize" | "Lkb_ReadAt" | "Lkb_WriteAt" => &[1],
        _ => &[],
    };
    let mut narrow = Vec::new();
    for (index, &value) in args.iter().enumerate() {
        narrow.push(value as u32);
        if split.contains(&index) {
            narrow.push((value >> 32) as u32);
        }
    }
    call32(ctx, m, dll, name, &narrow)
}

pub(super) fn k32(ctx: &ApiContext, m: &mut Sparse, x64: bool, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, x64, "KERNEL32.dll", name, args)
}

pub(super) fn ole(ctx: &ApiContext, m: &mut Sparse, x64: bool, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, x64, "ole32.dll", name, args)
}

/// What a call put in OUT (a pointer, a handle).
pub(super) fn out(m: &mut Sparse) -> u64 {
    m.read_ptr(OUT as u32).unwrap()
}

/// The HGLOBAL a stream (or lock bytes) lives in.
pub(super) fn hglobal(ctx: &ApiContext, m: &mut Sparse, x64: bool, of: &str, object: u64) -> u64 {
    m.write_ptr(OUT as u32, 0xDEAD_BEEF_DEAD_BEEF & if x64 { u64::MAX } else { 0xFFFF_FFFF }).unwrap();
    assert_eq!(ole(ctx, m, x64, of, &[object, OUT]), S_OK, "{of}");
    out(m)
}

/// A block's bytes, through GlobalLock.
pub(super) fn block(ctx: &ApiContext, m: &mut Sparse, x64: bool, handle: u64) -> Vec<u8> {
    let size = k32(ctx, m, x64, "GlobalSize", &[handle]);
    let data = k32(ctx, m, x64, "GlobalLock", &[handle]);
    let bytes = m.read_bytes(data as u32, size as usize).unwrap();
    k32(ctx, m, x64, "GlobalUnlock", &[handle]);
    bytes
}

pub(super) fn write(ctx: &ApiContext, m: &mut Sparse, x64: bool, stream: u64, bytes: &[u8]) -> u64 {
    m.write_bytes(BUFFER as u32, bytes).unwrap();
    ole(ctx, m, x64, "Stm_Write", &[stream, BUFFER, bytes.len() as u64, COUNT])
}

pub(super) fn read(ctx: &ApiContext, m: &mut Sparse, x64: bool, stream: u64, len: u64) -> (u64, Vec<u8>) {
    let hr = ole(ctx, m, x64, "Stm_Read", &[stream, BUFFER, len, COUNT]);
    let count = m.read_u32(COUNT as u32).unwrap();
    (hr, m.read_bytes(BUFFER as u32, count as usize).unwrap())
}

pub(super) fn seek(ctx: &ApiContext, m: &mut Sparse, x64: bool, stream: u64, to: i64, origin: u64) {
    assert_eq!(ole(ctx, m, x64, "Stm_Seek", &[stream, to as u64, origin, 0]), S_OK);
}

pub(super) const NAME: u64 = 0x300;
pub(super) const NAME2: u64 = 0x380;
pub(super) const STGM_RW_CREATE: u64 = 0x1012; // STGM_CREATE | SHARE_EXCLUSIVE | READWRITE
pub(super) const STGM_READ_EXCL: u64 = 0x10; // STGM_READ | SHARE_EXCLUSIVE
pub(super) const STGM_TRANSACTED: u64 = 0x1_0000;

pub(super) fn named(m: &mut Sparse, at: u64, name: &str) -> u64 {
    m.write_bytes(at as u32, &crate::win32::nt6::testing::wide(name)).unwrap();
    at
}

/// A new stream `name` in `storage` with `bytes`, released.
pub(super) fn put_stream(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: &str, bytes: &[u8]) {
    let at = named(m, NAME, name);
    assert_eq!(ole(ctx, m, x64, "Stg_CreateStream", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK, "{name}");
    let stream = out(m);
    for chunk in bytes.chunks(0x100) {
        assert_eq!(write(ctx, m, x64, stream, chunk), S_OK);
    }
    assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
}

/// All of stream `name` of `storage`, or the HRESULT opening it gave.
pub(super) fn get_stream(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: &str) -> Result<Vec<u8>, u64> {
    let at = named(m, NAME, name);
    let hr = ole(ctx, m, x64, "Stg_OpenStream", &[storage, at, 0, STGM_READ_EXCL, 0, OUT]);
    if hr != S_OK {
        return Err(hr);
    }
    let stream = out(m);
    let mut all = Vec::new();
    loop {
        let (_, chunk) = read(ctx, m, x64, stream, 0x100);
        if chunk.is_empty() {
            break;
        }
        all.extend(chunk);
    }
    assert_eq!(ole(ctx, m, x64, "Stm_Release", &[stream]), 0);
    Ok(all)
}

pub(super) fn large() -> Vec<u8> {
    (0..5000u32).map(|i| (i * 31 % 251) as u8).collect()
}

/// A compound file's streams and storages, read by the reader MSI
/// packages are read with: (path, CLSID of storages, bytes of streams).
pub(super) fn listing(bytes: Vec<u8>) -> Vec<(String, [u8; 16], Vec<u8>)> {
    let file = crate::win32::cfb::Cfb::parse(bytes).expect("a compound file");
    let mut out = vec![("".to_string(), file.entries[0].clsid, Vec::new())];
    fn walk(file: &crate::win32::cfb::Cfb, storage: usize, path: &str, out: &mut Vec<(String, [u8; 16], Vec<u8>)>) {
        for index in file.children(storage) {
            let entry = &file.entries[index];
            let name = format!("{path}/{}", String::from_utf16_lossy(&entry.name));
            if entry.kind == crate::win32::cfb::STREAM {
                out.push((name, [0; 16], file.read(index).unwrap()));
            } else {
                out.push((name.clone(), entry.clsid, Vec::new()));
                walk(file, index, &name, out);
            }
        }
    }
    walk(&file, 0, "", &mut out);
    out
}

pub(super) const STATS: u64 = 0x600;
pub(super) const TIMES: u64 = 0x900;
pub(super) const STG_E_REVERTED: u64 = 0x8003_0102;
pub(super) const STG_E_FILENOTFOUND: u64 = 0x8003_0002;
pub(super) const STG_E_FILEALREADYEXISTS: u64 = 0x8003_0050;
pub(super) const STG_E_ACCESSDENIED: u64 = 0x8003_0005;
pub(super) const STG_E_INVALIDNAME: u64 = 0x8003_00FC;
pub(super) const S_FALSE: u64 = 1;

/// The STATSTG at `at`, its name read (and freed by nobody: a test).
pub(super) fn read_stat(m: &mut Sparse, x64: bool, at: u64) -> super::Stat {
    let at = at as u32;
    let o = |offset: u32| if x64 { offset + 8 } else { offset };
    let name = m.read_ptr(at).unwrap() as u32;
    let u32_at = |m: &mut Sparse, offset: u32| m.read_u32(at + offset).unwrap();
    let u64_at = |m: &mut Sparse, offset: u32| m.read_u64(at + offset).unwrap();
    super::Stat {
        name: (name != 0).then(|| crate::win32::nt6::testing::read_wide(m, name)),
        kind: u32_at(m, if x64 { 8 } else { 4 }),
        size: u64_at(m, o(8)),
        mtime: u64_at(m, o(16)),
        ctime: u64_at(m, o(24)),
        atime: u64_at(m, o(32)),
        mode: u32_at(m, o(40)),
        clsid: m.read_bytes(at + o(48), 16).unwrap().try_into().unwrap(),
        state_bits: u32_at(m, o(64)),
    }
}

pub(super) fn stride(x64: bool) -> u64 {
    if x64 {
        80
    } else {
        72
    }
}

/// A new storage `name` in `storage`.
pub(super) fn put_storage(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: &str) -> u64 {
    let at = named(m, NAME2, name);
    assert_eq!(ole(ctx, m, x64, "Stg_CreateStorage", &[storage, at, STGM_RW_CREATE, 0, 0, OUT]), S_OK, "{name}");
    out(m)
}

/// Every element an enumerator gives from where it is, one Next each.
pub(super) fn enumerate(ctx: &ApiContext, m: &mut Sparse, x64: bool, enumerator: u64) -> Vec<super::Stat> {
    let mut all = Vec::new();
    loop {
        let hr = ole(ctx, m, x64, "Sen_Next", &[enumerator, 1, STATS, COUNT]);
        if hr != S_OK {
            assert_eq!((hr, m.read_u32(COUNT as u32)), (S_FALSE, Some(0)));
            break;
        }
        all.push(read_stat(m, x64, STATS));
    }
    all
}

pub(super) fn enum_names(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64) -> Vec<String> {
    assert_eq!(ole(ctx, m, x64, "Stg_EnumElements", &[storage, 0, 0, 0, OUT]), S_OK);
    let enumerator = out(m);
    let names = enumerate(ctx, m, x64, enumerator).into_iter().map(|stat| stat.name.unwrap()).collect();
    assert_eq!(ole(ctx, m, x64, "Sen_Release", &[enumerator]), 0);
    names
}

pub(super) fn set_times(ctx: &ApiContext, m: &mut Sparse, x64: bool, storage: u64, name: Option<&str>, ctime: Option<u64>, mtime: Option<u64>) -> u64 {
    let at = name.map_or(0, |name| named(m, NAME2, name));
    m.write_u64(TIMES as u32, ctime.unwrap_or(0)).unwrap();
    m.write_u64(TIMES as u32 + 8, mtime.unwrap_or(0)).unwrap();
    m.write_u64(TIMES as u32 + 16, 0x1234).unwrap();
    let (c, a, w) = (ctime.map_or(0, |_| TIMES), TIMES + 16, mtime.map_or(0, |_| TIMES + 8));
    ole(ctx, m, x64, "Stg_SetElementTimes", &[storage, at, c, a, w])
}

/// A storage in memory (StgCreateDocfile with no name).
pub(super) fn scratch(ctx: &ApiContext, m: &mut Sparse, x64: bool) -> u64 {
    assert_eq!(ole(ctx, m, x64, "StgCreateDocfile", &[0, STGM_RW_CREATE, 0, OUT]), S_OK);
    out(m)
}
