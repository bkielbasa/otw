//! A swap chain's frame latency waitable object (#1965), against
//! Windows' answers to `flw1965.c` (testdata/flw1965-windows.txt): OBS
//! Studio's D3D11 preview asks for one and gives up on its swap chain
//! without it.

use super::*;
use crate::win32::nt6::testing::{x64, x86, Sparse};

const WINDOWS: &str = include_str!("testdata/flw1965-windows.txt");
const WAIT_TIMEOUT: u32 = 0x102;

/// What Windows printed after `key=`.
fn windows(key: &str) -> &'static str {
    let prefix = format!("{key}=");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {key} in the testdata"))
}

fn hr(outcome: ApiOutcome) -> u64 {
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn chain_call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    hr(call(ctx, m, &format!("{}{name}", com::prefix(Kind::SwapChain)), args).unwrap())
}

fn kernel32(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
}

/// CreateSwapChainForHwnd with DXGI_SWAP_CHAIN_DESC1 `flags`, as the
/// probe makes it: 256 x 128 BGRA, two buffers, flip discard.
fn chain(ctx: &ApiContext, m: &mut Sparse, flags: u32) -> (u64, u32) {
    let (device, _) = create_device(ctx, m, 0);
    let factory = singleton(ctx, m, Kind::Factory);
    let fields = [256u32, 128, format::B8G8R8A8_UNORM, 0, 1, 0, 0x20, 2, 0, 4, 0, flags];
    let desc: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
    let _ = m.write_bytes(0x8000, &desc);
    let _ = m.write_u64(0x8100, 0);
    let hr = hr(call(ctx, m, "D3D_Factory_CreateSwapChainForHwnd", &[u64::from(factory), u64::from(device), 0, 0x8000, 0, 0, 0x8100]).unwrap());
    (hr, get_ptr(m, 0x8100))
}

/// GetMaximumFrameLatency as the probe prints it.
fn latency(ctx: &ApiContext, m: &mut Sparse, chain: u32) -> String {
    let _ = m.write_u32(0x8200, 0xDEAD);
    let hr = chain_call(ctx, m, "GetMaximumFrameLatency", &[u64::from(chain), 0x8200]);
    format!("0x{hr:08x} value={}", m.read_u32(0x8200).unwrap())
}

/// How many waits succeed at once: the semaphore's count.
fn drain(ctx: &ApiContext, m: &mut Sparse, handle: u32) -> String {
    let mut n = 0;
    while n < 40 && kernel32(ctx, m, "WaitForSingleObject", &[handle, 0]) == 0 {
        n += 1;
    }
    n.to_string()
}

fn present(ctx: &ApiContext, m: &mut Sparse, chain: u32) -> u64 {
    chain_call(ctx, m, "Present", &[u64::from(chain), 0, 0])
}

/// SetMaximumFrameLatency over 0, 1, 2, 16, 17, 3 as the probe calls it.
fn sets(ctx: &ApiContext, m: &mut Sparse, chain: u32, key: &str) {
    for value in [0u32, 1, 2, 16, 17, 3] {
        let hr = chain_call(ctx, m, "SetMaximumFrameLatency", &[u64::from(chain), u64::from(value)]);
        assert_eq!(format!("0x{hr:08x}"), windows(&format!("{key}.set({value})")));
        assert_eq!(latency(ctx, m, chain), windows(&format!("{key}.after_set({value}).get")), "after {value}");
    }
}

#[test]
fn a_waitable_swap_chain_has_a_semaphore_at_one_that_each_present_raises() {
    for (ctx, mut m) in [x64(), x86()] {
        let m = &mut m;
        let (hr, sc) = chain(&ctx, m, FRAME_LATENCY_WAITABLE_OBJECT);
        assert_eq!(format!("0x{hr:08x}"), windows("waitable.create"));
        assert_eq!(latency(&ctx, m, sc), windows("waitable.initial.get"));
        let h = chain_call(&ctx, m, "GetFrameLatencyWaitableObject", &[u64::from(sc)]) as u32;
        let h2 = chain_call(&ctx, m, "GetFrameLatencyWaitableObject", &[u64::from(sc)]) as u32;
        assert_ne!(h, 0);
        assert_eq!(windows("waitable.handle"), "nonzero again=other");
        assert!(h2 != 0 && h2 != h, "a second handle to it");
        let pid = ctx.shared.borrow().pid;
        assert!(crate::win32::kobj::with(|k| matches!(k.get(pid, h), Some(crate::win32::kobj::Object::Semaphore { .. }))));
        assert_eq!(windows("waitable.fresh.type"), "Semaphore");
        for i in 0..3 {
            let got = kernel32(&ctx, m, "WaitForSingleObject", &[h, 0]);
            assert_eq!(format!("0x{got:x}"), windows(&format!("waitable.wait0[{i}]")), "wait {i}");
        }
        assert_eq!(format!("0x{:08x}", present(&ctx, m, sc)), windows("waitable.present"));
        assert_eq!(format!("0x{:x}", kernel32(&ctx, m, "WaitForSingleObject", &[h, 2000])), windows("waitable.wait_after_present"));
        assert_eq!(kernel32(&ctx, m, "WaitForSingleObject", &[h2, 0]), WAIT_TIMEOUT, "one semaphore behind both");
        assert_eq!(format!("0x{:x}", kernel32(&ctx, m, "WaitForSingleObject", &[h, 0])), windows("waitable.wait0_after"));
        // Not held at the latency: three Presents, three frames.
        for _ in 0..3 {
            present(&ctx, m, sc);
        }
        assert_eq!(drain(&ctx, m, h), windows("waitable.three_presents.drained"));
        // A rise from 1 to 2, 16 and 17 frees 16 more; going down to 3
        // takes none back, and Presents still add one each.
        sets(&ctx, m, sc, "waitable");
        assert_eq!(drain(&ctx, m, h), windows("waitable.after_sets.drained"));
        for _ in 0..5 {
            present(&ctx, m, sc);
        }
        assert_eq!(drain(&ctx, m, h), windows("waitable.five_presents_at_3.drained"));
        // The program closes what it was given; the swap chain keeps its own.
        assert_eq!(kernel32(&ctx, m, "CloseHandle", &[h]).to_string(), windows("waitable.close"));
        assert_eq!(kernel32(&ctx, m, "CloseHandle", &[h2]).to_string(), windows("waitable.close_again"));
        let again = chain_call(&ctx, m, "GetFrameLatencyWaitableObject", &[u64::from(sc)]) as u32;
        assert_eq!(if again != 0 { "nonzero" } else { "null" }, windows("waitable.after_close"));
        present(&ctx, m, sc);
        assert_eq!(kernel32(&ctx, m, "WaitForSingleObject", &[again, 0]), 0, "the reopened handle is the same semaphore");
        kernel32(&ctx, m, "CloseHandle", &[again]);
    }
}

#[test]
fn a_swap_chain_without_the_flag_has_no_waitable_object_nor_latency() {
    for (ctx, mut m) in [x64(), x86()] {
        let m = &mut m;
        let (hr, sc) = chain(&ctx, m, 0);
        assert_eq!(format!("0x{hr:08x}"), windows("plain.create"));
        assert_eq!(latency(&ctx, m, sc), windows("plain.initial.get"));
        let h = chain_call(&ctx, m, "GetFrameLatencyWaitableObject", &[u64::from(sc)]);
        assert_eq!(if h != 0 { "nonzero" } else { "null" }, windows("plain.handle"));
        sets(&ctx, m, sc, "plain");
    }
}

#[test]
fn the_dxgi_device_keeps_its_own_latency_of_three() {
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    let Some(Object::Device { dxgi, .. }) = object(&ctx, device) else { panic!("a device") };
    let _ = m.write_u32(0x8200, 0xDEAD);
    let hr = hr(call(&ctx, &mut m, &format!("{}GetMaximumFrameLatency", com::prefix(Kind::DxgiDevice)), &[u64::from(dxgi), 0x8200]).unwrap());
    assert_eq!(format!("0x{hr:08x} value={}", m.read_u32(0x8200).unwrap()), windows("device1.get"));
}

#[test]
fn the_last_release_closes_the_swap_chains_own_handle() {
    let (ctx, mut m) = x64();
    let (_, sc) = chain(&ctx, &mut m, FRAME_LATENCY_WAITABLE_OBJECT);
    let Some(Object::SwapChain(c)) = object(&ctx, sc) else { panic!("a swap chain") };
    let own = c.waitable.unwrap().semaphore;
    let pid = ctx.shared.borrow().pid;
    let given = chain_call(&ctx, &mut m, "GetFrameLatencyWaitableObject", &[u64::from(sc)]) as u32;
    assert_eq!(chain_call(&ctx, &mut m, "Release", &[u64::from(sc)]), 0);
    assert!(!crate::win32::kobj::with(|k| k.owns(pid, own)));
    // The program's copy still waits on it.
    assert_eq!(kernel32(&ctx, &mut m, "WaitForSingleObject", &[given, 0]), 0);
}

#[test]
fn the_older_descriptions_carry_the_flag_where_each_width_puts_it() {
    for (_ctx, mut m) in [x64(), x86()] {
        let wide = ptr(&mut m) == 8;
        let mut desc = vec![0u8; 72];
        desc[if wide { 64 } else { 56 }..][..4].copy_from_slice(&FRAME_LATENCY_WAITABLE_OBJECT.to_le_bytes());
        let _ = m.write_bytes(0x8000, &desc);
        assert_eq!(swap_chain_desc_flags_at(&mut m, 0x8000), FRAME_LATENCY_WAITABLE_OBJECT);
    }
}
