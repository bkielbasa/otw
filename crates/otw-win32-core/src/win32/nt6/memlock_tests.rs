//! `memlock` against what Windows answered `vsc2197.c vlock` and `qws`
//! (`testdata/vsc2197-windows.txt`; Server 2025 and 2022, x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::PageAccess;
use crate::win32::nt6::testing::{last_error, Sparse};
use crate::win32::GuestMemory;

/// A process's memory that VirtualAlloc can map in (`Sparse` maps
/// nothing): regions handed out from 16 MiB up.
struct Space(Sparse, u32);

impl GuestMemory for Space {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let at = self.1.max(preferred);
        self.1 = at + size.div_ceil(0x1_0000) * 0x1_0000;
        Some(at)
    }
    fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn unmap(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn set_page_access(&mut self, _va: u64, _size: u64, _access: PageAccess) -> bool {
        true
    }
}

fn space(wide: bool) -> (ApiContext, Space) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = wide;
    (ctx, Space(Sparse::new(if wide { 8 } else { 4 }), 0x0100_0000))
}

fn x64() -> (ApiContext, Space) {
    space(true)
}

fn x86() -> (ApiContext, Space) {
    space(false)
}

fn call(ctx: &ApiContext, m: &mut Space, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt6::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
}

const WINDOWS: &str = include_str!("testdata/vsc2197-windows.txt");

fn windows(version: &str, bits: &str, section: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} {section} {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

/// The probe's regions: 64 KiB committed read-write (the first half of
/// 128 KiB reserved), 64 KiB reserved, a page each read-only, no-access
/// and guarded, where the process's memory has room.
struct Regions {
    p: u64,
    reserved: u64,
    ro: u64,
    na: u64,
    guard: u64,
}

fn alloc(ctx: &ApiContext, m: &mut Space, at: u64, size: u32, kind: u32, protect: u32) -> u64 {
    u64::from(vmem::alloc(ctx, m, at as u32, size, kind, protect).unwrap_or_else(|e| panic!("VirtualAlloc: {e}")))
}

fn regions(ctx: &ApiContext, m: &mut Space) -> Regions {
    let p = alloc(ctx, m, 0, 0x20000, 0x2000, 4);
    alloc(ctx, m, p, 0x10000, 0x1000, 4);
    Regions {
        p,
        reserved: alloc(ctx, m, 0, 0x10000, 0x2000, 4),
        ro: alloc(ctx, m, 0, 0x1000, 0x3000, 2),
        na: alloc(ctx, m, 0, 0x1000, 0x3000, 1),
        guard: alloc(ctx, m, 0, 0x1000, 0x3000, 0x104),
    }
}

fn api(ctx: &ApiContext, m: &mut Space, name: &str, address: u64, size: u64) -> String {
    ctx.shared.borrow_mut().last_error = 0;
    let r = call(ctx, m, name, &[address, size]);
    format!("ret {r} err {}", last_error(ctx))
}

#[test]
fn pages_lock_and_unlock_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        let r = regions(&ctx, &mut m);
        let (p, reserved, ro, na, guard) = (r.p, r.reserved, r.ro, r.na, r.guard);
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, "vlock", case);
            let (lock, unlock) = ("VirtualLock", "VirtualUnlock");
            assert_eq!(api(&ctx, &mut m, unlock, p, 0x1000), w("unlock-never-locked"));
            assert_eq!(api(&ctx, &mut m, lock, p, 0x1000), w("lock-page"));
            assert_eq!(api(&ctx, &mut m, lock, p, 0x1000), w("lock-again"));
            assert_eq!(api(&ctx, &mut m, unlock, p, 0x1000), w("unlock"));
            assert_eq!(api(&ctx, &mut m, unlock, p, 0x1000), w("unlock-again"));
            assert_eq!(api(&ctx, &mut m, lock, p + 0x10, 0x10), w("lock-unaligned"));
            assert_eq!(api(&ctx, &mut m, unlock, p + 0x800, 1), w("unlock-unaligned-other"));
            assert_eq!(api(&ctx, &mut m, lock, p + 0x2000, 0x2000), w("lock-two-pages"));
            assert_eq!(api(&ctx, &mut m, unlock, p + 0x2000, 0x1000), w("unlock-first-of-two"));
            assert_eq!(api(&ctx, &mut m, unlock, p + 0x3000, 0x1000), w("unlock-second-of-two"));
            api(&ctx, &mut m, lock, p + 0x5000, 0x1000);
            assert_eq!(api(&ctx, &mut m, unlock, p + 0x5000, 0x2000), w("unlock-span-partly-locked"));
            assert_eq!(api(&ctx, &mut m, unlock, p + 0x5000, 0x1000), w("unlock-after-span"));
            assert_eq!(api(&ctx, &mut m, lock, p, 0), w("lock-size0"));
            assert_eq!(api(&ctx, &mut m, unlock, p, 0), w("unlock-size0"));
            assert_eq!(api(&ctx, &mut m, lock, reserved, 0x1000), w("lock-reserved"));
            assert_eq!(api(&ctx, &mut m, lock, ro, 0x1000), w("lock-readonly"));
            assert_eq!(api(&ctx, &mut m, unlock, ro, 0x1000), w("unlock-readonly"));
            assert_eq!(api(&ctx, &mut m, lock, na, 0x1000), w("lock-noaccess"));
            assert_eq!(api(&ctx, &mut m, lock, guard, 0x1000), w("lock-guard"));
            assert_eq!(api(&ctx, &mut m, lock, 0, 0x1000), w("lock-null"));
            // (Server 2022's 32-bit run had the probe's next region right
            // after the 64 KiB, committed: TRUE there.)
            if (version, bits) != ("2022", "x86") {
                assert_eq!(api(&ctx, &mut m, lock, p + 0xF000, 0x2000), w("lock-past-commit"));
            }
            api(&ctx, &mut m, lock, p + 0x8000, 0x1000);
            assert_eq!(vmem::free(&ctx, &mut m, (p + 0x8000) as u32, 0x1000, 0x4000), Ok(()));
            assert_eq!(api(&ctx, &mut m, unlock, p + 0x8000, 0x1000), w("unlock-decommitted"));
            alloc(&ctx, &mut m, p + 0x8000, 0x1000, 0x1000, 4);
        }
    }
}

#[test]
fn more_pages_than_the_working_set_s_minimum_are_refused_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        let big = alloc(&ctx, &mut m, 0, 64 << 20, 0x3000, 4);
        assert_eq!(api(&ctx, &mut m, "VirtualLock", big, 64 << 20), windows("2025", bits, "vlock", "lock-64mib"));
        assert!(ctx.shared.borrow().ext.get::<Locked>().0.is_empty(), "nothing locked");
        // The minimum's 50 pages lock; one more does not.
        assert_eq!(api(&ctx, &mut m, "VirtualLock", big, 50 << 12), "ret 1 err 0");
        assert_eq!(api(&ctx, &mut m, "VirtualLock", big + (50 << 12), 0x1000), "ret 0 err 1453");
    }
}

#[test]
fn working_set_entries_have_windows_attributes() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        let r = regions(&ctx, &mut m);
        let rwx = alloc(&ctx, &mut m, 0, 0x1000, 0x3000, 0x40);
        api(&ctx, &mut m, "VirtualLock", r.p + 0x1000, 0x1000);
        let width = u64::from(m.ptr_size());
        let list = 0x1_0000u64;
        // A touched read-write page, a locked one, a reserved one, a free
        // one, a read-write-execute one (entries 0, 2, 3, 4 and 6).
        let pages = [(r.p, "0"), (r.p + 0x1000, "2"), (r.reserved, "3"), (0x1000, "4"), (rwx, "6")];
        for (i, (address, _)) in pages.iter().enumerate() {
            m.write_ptr((list + i as u64 * 2 * width) as u32, *address).unwrap();
        }
        let size = pages.len() as u64 * 2 * width;
        ctx.shared.borrow_mut().last_error = 0;
        let r = call(&ctx, &mut m, "K32QueryWorkingSetEx", &[u64::from(u32::MAX), list, size]);
        assert_eq!(format!("ret {r} err {}", last_error(&ctx)), windows("2025", bits, "qws", "call"));
        for (i, (address, entry)) in pages.iter().enumerate() {
            let at = list + i as u64 * 2 * width;
            assert_eq!(m.read_ptr(at as u32).unwrap(), *address, "the address is left");
            let raw = m.read_ptr((at + width) as u32).unwrap() & u64::from(u32::MAX);
            let raw = if raw == 0 { "0".to_string() } else { format!("{raw:#x}") };
            assert_eq!(raw, windows("2025", bits, "qws", &format!("entry {entry} raw-low32")), "entry {entry}");
        }
        assert_eq!(format!("{}", 2 * width), windows("2025", bits, "qws", "entry-size"));
        // An image's header page.
        assert_eq!(format!("{:#x}", attributes(0x1000, 2, 0x100_0000, false)), windows("2025", bits, "qws", "entry 7 raw-low32"));
        for (size, case) in [(2 * width - 1, "size-small"), (0, "size-0"), (3 * width, "size-one-and-half")] {
            ctx.shared.borrow_mut().last_error = 0;
            let r = call(&ctx, &mut m, "K32QueryWorkingSetEx", &[u64::from(u32::MAX), list, size]);
            assert_eq!(format!("ret {r} err {}", last_error(&ctx)), windows("2025", bits, "qws", case), "{case}");
        }
        ctx.shared.borrow_mut().last_error = 0;
        let r = call(&ctx, &mut m, "QueryWorkingSetEx", &[0, list, size]);
        assert_eq!(format!("ret {r} err {}", last_error(&ctx)), windows("2025", bits, "qws", "null-handle"));
    }
}

/// NtLockVirtualMemory (#2255): five bytes into a page, ten bytes, as
/// `ntdll2255 obj` asked.
#[test]
fn the_native_calls_lock_whole_pages() {
    use crate::win32::GuestMemoryAt;
    let answers = include_str!("../testdata/ntdll2255-windows.txt");
    let expected = answers.lines().find_map(|line| line.strip_prefix("obj NtLockVirtualMemory: ")).unwrap();
    for (ctx, mut m) in [x64(), x86()] {
        let page = alloc(&ctx, &mut m, 0, 0x1000, 0x3000, 4);
        let at = page + 0x100;
        let mut lock = |name: &str, kind: u64| {
            m.write_ptr_at(at, page + 5).unwrap();
            m.write_ptr_at(at + 8, 10).unwrap();
            let got = crate::win32::ntdll_more::call(&ctx, &mut m, name, &[0xFFFF_FFFF, at, at + 8, kind]).unwrap().value;
            (got, m.read_ptr_at(at).unwrap(), m.read_ptr_at(at + 8).unwrap())
        };
        let (locked, base, size) = lock("NtLockVirtualMemory", 1);
        let (unlocked, _, freed) = lock("NtUnlockVirtualMemory", 1);
        let (again, _, _) = lock("NtUnlockVirtualMemory", 1);
        let (kind, _, _) = lock("NtLockVirtualMemory", 0);
        assert_eq!(format!("{locked:08X} {} {size} unlock {unlocked:08X} {freed} again {again:08X} type {kind:08X}", u8::from(base == page)), expected);
    }
}
