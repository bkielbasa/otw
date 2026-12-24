//! The adapters DXGI lists and the devices made on them (#1821), as
//! measured on Windows without a GPU driver (`gpu1799`): two adapters, the
//! display one with the output and the software one (WARP's) without.

use super::*;
use crate::win32::nt6::testing::{x64, x86, Sparse};

fn hr(outcome: ApiOutcome) -> u64 {
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn invoke(ctx: &ApiContext, m: &mut Sparse, kind: Kind, method: &str, args: &[u64]) -> u64 {
    hr(call(ctx, m, &format!("{}{method}", com::prefix(kind)), args).unwrap())
}

fn factory(ctx: &ApiContext, m: &mut Sparse) -> u64 {
    u64::from(singleton(ctx, m, Kind::Factory))
}

/// EnumAdapters(index) as (result, adapter object).
fn enum_adapter(ctx: &ApiContext, m: &mut Sparse, method: &str, index: u64) -> (u64, u32) {
    let f = factory(ctx, m);
    let _ = m.write_u64(0x9000, 0);
    let hr = invoke(ctx, m, Kind::Factory, method, &[f, index, 0x9000]);
    (hr, get_ptr(m, 0x9000))
}

/// The desc bytes `method` writes for `adapter` (a generous buffer).
fn desc(ctx: &ApiContext, m: &mut Sparse, adapter: u32, method: &str) -> Vec<u8> {
    let _ = m.write_bytes(0xA000, &[0xCC; 400]);
    assert_eq!(invoke(ctx, m, Kind::Adapter, method, &[u64::from(adapter), 0xA000]), S_OK);
    m.read_bytes(0xA000, 400).unwrap()
}

fn u32_in(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn name_in(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes[..256].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

fn both(ctx: &ApiContext, m: &mut Sparse) -> (u32, u32) {
    (enum_adapter(ctx, m, "EnumAdapters", 0).1, enum_adapter(ctx, m, "EnumAdapters", 1).1)
}

#[test]
fn the_factory_lists_two_adapters_in_that_order() {
    for (ctx, mut m) in [x64(), x86()] {
        for method in ["EnumAdapters", "EnumAdapters1"] {
            let (hr0, a0) = enum_adapter(&ctx, &mut m, method, 0);
            let (hr1, a1) = enum_adapter(&ctx, &mut m, method, 1);
            assert_eq!((hr0, hr1), (S_OK, S_OK));
            assert!(a0 != 0 && a1 != 0 && a0 != a1);
            assert_eq!(enum_adapter(&ctx, &mut m, method, 2), (DXGI_ERROR_NOT_FOUND, 0));
            assert_eq!(enum_adapter(&ctx, &mut m, method, 7), (DXGI_ERROR_NOT_FOUND, 0));
            // The same objects every time.
            assert_eq!(enum_adapter(&ctx, &mut m, method, 0).1, a0);
            assert_eq!(enum_adapter(&ctx, &mut m, method, 1).1, a1);
            assert_eq!(adapter_index(&ctx, a0), 0);
            assert_eq!(adapter_index(&ctx, a1), 1);
        }
    }
}

#[test]
fn every_description_version_has_the_measured_strings_flags_and_ids() {
    let (ctx, mut m) = x64();
    let (a0, a1) = both(&ctx, &mut m);
    for (adapter, software) in [(a0, false), (a1, true)] {
        for method in ["GetDesc", "GetDesc1", "GetDesc2", "GetDesc3"] {
            let d = desc(&ctx, &mut m, adapter, method);
            assert_eq!(name_in(&d), "Microsoft Basic Render Driver", "{method}");
            // Vendor, device, subsystem, revision.
            assert_eq!([u32_in(&d, 256), u32_in(&d, 260), u32_in(&d, 264), u32_in(&d, 268)], [0x1414, 0x8C, 0, 0]);
            // No dedicated memory, shared system memory half the memory.
            assert_eq!(u64::from_le_bytes(d[272..280].try_into().unwrap()), 0);
            assert_eq!(u64::from_le_bytes(d[280..288].try_into().unwrap()), 0);
            assert_ne!(u64::from_le_bytes(d[288..296].try_into().unwrap()), 0);
            // The flags, after the LUID (296..304).
            let flags = match method {
                "GetDesc" => None,
                "GetDesc3" => Some(0x2C | u32::from(software) * 2),
                _ => Some(u32::from(software) * 2),
            };
            if let Some(flags) = flags {
                assert_eq!(u32_in(&d, 304), flags, "{method} of adapter {}", u32::from(software));
            }
            if method == "GetDesc2" || method == "GetDesc3" {
                assert_eq!((u32_in(&d, 308), u32_in(&d, 312)), (4, 4));
            }
            // Nothing is written after the structure.
            let size = match method {
                "GetDesc" => 304,
                "GetDesc1" => 312,
                _ => 320,
            };
            assert!(d[size..].iter().all(|&b| b == 0xCC), "{method} wrote past {size}");
        }
    }
}

#[test]
fn a_32_bit_description_has_four_byte_sizes() {
    let (ctx, mut m) = x86();
    let (_, a1) = both(&ctx, &mut m);
    let d = desc(&ctx, &mut m, a1, "GetDesc3");
    // Sizes 272..284, LUID 284..292, flags 292, preemption 296, 300.
    assert_eq!(u32_in(&d, 272), 0);
    assert_eq!(u32_in(&d, 276), 0);
    assert_ne!(u32_in(&d, 280), 0);
    assert_eq!(u32_in(&d, 284) as u64, adapter_luid(1));
    assert_eq!(u32_in(&d, 292), 0x2E);
    assert_eq!((u32_in(&d, 296), u32_in(&d, 300)), (4, 4));
    assert!(d[304..].iter().all(|&b| b == 0xCC));
}

#[test]
fn the_shared_memory_is_half_the_memory() {
    assert_eq!(shared_memory(Some(17_174_360_064)), 8_587_180_032);
    assert_eq!(shared_memory(None), 1 << 30);
}

#[test]
fn the_luids_differ_and_do_not_change() {
    let (ctx, mut m) = x64();
    let (a0, a1) = both(&ctx, &mut m);
    let luid = |m: &mut Sparse, a| u64::from_le_bytes(desc(&ctx, m, a, "GetDesc1")[296..304].try_into().unwrap());
    let (l0, l1) = (luid(&mut m, a0), luid(&mut m, a1));
    assert_ne!(l0, l1);
    assert_eq!((luid(&mut m, a0), luid(&mut m, a1)), (l0, l1));
    assert_eq!((l0, l1), (adapter_luid(0), adapter_luid(1)));
}

#[test]
fn only_the_display_adapter_has_an_output() {
    let (ctx, mut m) = x64();
    let (a0, a1) = both(&ctx, &mut m);
    let outputs = |ctx: &ApiContext, m: &mut Sparse, a: u32, i: u64| {
        let _ = m.write_u64(0x9100, 0);
        let hr = invoke(ctx, m, Kind::Adapter, "EnumOutputs", &[u64::from(a), i, 0x9100]);
        (hr, get_ptr(m, 0x9100))
    };
    assert_eq!(outputs(&ctx, &mut m, a0, 0).0, S_OK);
    assert_ne!(outputs(&ctx, &mut m, a0, 0).1, 0);
    assert_eq!(outputs(&ctx, &mut m, a0, 1), (DXGI_ERROR_NOT_FOUND, 0));
    assert_eq!(outputs(&ctx, &mut m, a1, 0), (DXGI_ERROR_NOT_FOUND, 0));
    assert_eq!(outputs(&ctx, &mut m, a1, 1), (DXGI_ERROR_NOT_FOUND, 0));
}

#[test]
fn the_newer_factory_and_adapter_interfaces_answer() {
    let (ctx, mut m) = x64();
    let (a0, _) = both(&ctx, &mut m);
    let f = singleton(&ctx, &mut m, Kind::Factory);
    for iid in [com::IDXGIFACTORY3, com::IDXGIFACTORY4, com::IDXGIFACTORY5, com::IDXGIFACTORY6] {
        let _ = m.write_bytes(0x9200, &com::guid_bytes(iid));
        assert_eq!(invoke(&ctx, &mut m, Kind::Factory, "QueryInterface", &[u64::from(f), 0x9200, 0x9210]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9210), f);
    }
    for iid in [com::IDXGIADAPTER3, com::IDXGIADAPTER4] {
        let _ = m.write_bytes(0x9200, &com::guid_bytes(iid));
        assert_eq!(invoke(&ctx, &mut m, Kind::Adapter, "QueryInterface", &[u64::from(a0), 0x9200, 0x9210]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9210), a0);
    }
}

#[test]
fn enumerating_by_gpu_preference_gives_the_same_two_in_the_same_order() {
    let (ctx, mut m) = x64();
    let (a0, a1) = both(&ctx, &mut m);
    let f = factory(&ctx, &mut m);
    let _ = m.write_bytes(0x9200, &com::guid_bytes(com::IDXGIADAPTER1));
    for preference in [0u64, 1, 2] {
        for (index, adapter) in [(0u64, a0), (1, a1)] {
            let _ = m.write_u64(0x9210, 0);
            assert_eq!(invoke(&ctx, &mut m, Kind::Factory, "EnumAdapterByGpuPreference", &[f, index, preference, 0x9200, 0x9210]), S_OK);
            assert_eq!(get_ptr(&mut m, 0x9210), adapter);
        }
        assert_eq!(invoke(&ctx, &mut m, Kind::Factory, "EnumAdapterByGpuPreference", &[f, 2, preference, 0x9200, 0x9210]), DXGI_ERROR_NOT_FOUND);
        assert_eq!(get_ptr(&mut m, 0x9210), 0);
    }
}

#[test]
fn enumerating_by_luid_finds_each_adapter_and_no_other() {
    // A 64-bit caller passes the LUID in one argument.
    let (ctx, mut m) = x64();
    let (a0, a1) = both(&ctx, &mut m);
    let f = factory(&ctx, &mut m);
    let _ = m.write_bytes(0x9200, &com::guid_bytes(com::IDXGIADAPTER));
    for (luid, adapter) in [(adapter_luid(0), a0), (adapter_luid(1), a1)] {
        assert_eq!(invoke(&ctx, &mut m, Kind::Factory, "EnumAdapterByLuid", &[f, luid, 0x9200, 0x9210]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9210), adapter);
    }
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, "EnumAdapterByLuid", &[f, 0x1234, 0x9200, 0x9210]), DXGI_ERROR_NOT_FOUND);
    assert_eq!(get_ptr(&mut m, 0x9210), 0);
    // A 32-bit caller passes it as two stack slots.
    let (ctx, mut m) = x86();
    let (a0, a1) = both(&ctx, &mut m);
    let f = factory(&ctx, &mut m);
    let _ = m.write_bytes(0x9200, &com::guid_bytes(com::IDXGIADAPTER));
    for (luid, adapter) in [(adapter_luid(0), a0), (adapter_luid(1), a1)] {
        assert_eq!(invoke(&ctx, &mut m, Kind::Factory, "EnumAdapterByLuid", &[f, luid & 0xFFFF_FFFF, luid >> 32, 0x9200, 0x9210]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9210), adapter);
    }
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, "EnumAdapterByLuid", &[f, 5, 0, 0x9200, 0x9210]), DXGI_ERROR_NOT_FOUND);
}

#[test]
fn the_warp_adapter_is_the_software_one() {
    let (ctx, mut m) = x64();
    let (_, a1) = both(&ctx, &mut m);
    let f = factory(&ctx, &mut m);
    let _ = m.write_bytes(0x9200, &com::guid_bytes(com::IDXGIADAPTER1));
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, "EnumWarpAdapter", &[f, 0x9200, 0x9210]), S_OK);
    assert_eq!(get_ptr(&mut m, 0x9210), a1);
}

/// D3D11CreateDevice(adapter, type, flags) as (result, adapter the new
/// device's DXGI side reports, feature level).
fn create(ctx: &ApiContext, m: &mut Sparse, adapter: u32, driver_type: u64, flags: u64) -> (u64, Option<u32>, u32) {
    for at in [0x9300, 0x9310, 0x9320] {
        let _ = m.write_u64(at, 0);
    }
    let hr = hr(call(ctx, m, "D3D11CreateDevice", &[u64::from(adapter), driver_type, 0, flags, 0, 0, 7, 0x9300, 0x9310, 0x9320]).unwrap());
    let device = get_ptr(m, 0x9300);
    if device == 0 {
        assert_eq!(get_ptr(m, 0x9320), 0, "no context without a device");
        return (hr, None, 0);
    }
    let Some(Object::Device { dxgi, .. }) = object(ctx, device) else { panic!("a device") };
    let _ = m.write_u64(0x9400, 0);
    assert_eq!(invoke(ctx, m, Kind::DxgiDevice, "GetAdapter", &[u64::from(dxgi), 0x9400]), S_OK);
    (hr, Some(adapter_index(ctx, get_ptr(m, 0x9400))), m.read_u32(0x9310).unwrap())
}

#[test]
fn a_device_lands_on_the_adapter_windows_gives_it() {
    const UNKNOWN: u64 = 0;
    const HARDWARE: u64 = 1;
    const WARP: u64 = 5;
    for (ctx, mut m) in [x64(), x86()] {
        let (a0, a1) = both(&ctx, &mut m);
        let level = FEATURE_LEVEL;
        // No adapter: the display adapter for hardware, the software one for WARP.
        assert_eq!(create(&ctx, &mut m, 0, HARDWARE, 0x20), (S_OK, Some(0), level));
        assert_eq!(create(&ctx, &mut m, 0, WARP, 0x20), (S_OK, Some(1), level));
        // An adapter and UNKNOWN: that adapter.
        assert_eq!(create(&ctx, &mut m, a0, UNKNOWN, 0x20), (S_OK, Some(0), level));
        assert_eq!(create(&ctx, &mut m, a1, UNKNOWN, 0x20), (S_OK, Some(1), level));
        // The device's DXGI parent chain gives the same adapter.
        let _ = create(&ctx, &mut m, 0, WARP, 0);
        let Some(Object::Device { dxgi, adapter, .. }) = object(&ctx, get_ptr(&mut m, 0x9300)) else { panic!("a device") };
        assert_eq!(adapter, 1);
        let _ = m.write_bytes(0x9500, &com::guid_bytes(com::IDXGIADAPTER));
        assert_eq!(invoke(&ctx, &mut m, Kind::DxgiDevice, "GetParent", &[u64::from(dxgi), 0x9500, 0x9510]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9510), a1);
    }
}

#[test]
fn a_device_with_video_support_is_refused_for_every_driver_type() {
    let (ctx, mut m) = x64();
    let (a0, a1) = both(&ctx, &mut m);
    for (adapter, driver_type) in [(0, 1), (0, 5), (a0, 0), (a1, 0)] {
        let before = ctx.shared.borrow().ext.get::<State>().objects.len();
        assert_eq!(create(&ctx, &mut m, adapter, driver_type, 0x800 | 0x20), (DXGI_ERROR_UNSUPPORTED, None, 0));
        assert_eq!(create(&ctx, &mut m, adapter, driver_type, 0x800), (DXGI_ERROR_UNSUPPORTED, None, 0));
        assert_eq!(ctx.shared.borrow().ext.get::<State>().objects.len(), before, "nothing made");
    }
}

#[test]
fn the_threading_support_is_concurrent_creates_and_no_command_lists() {
    let (ctx, mut m) = x64();
    let _ = create(&ctx, &mut m, 0, 1, 0x20);
    let device = get_ptr(&mut m, 0x9300);
    let _ = m.write_bytes(0xB000, &[0xCC; 16]);
    // D3D11_FEATURE_THREADING
    assert_eq!(invoke(&ctx, &mut m, Kind::Device, "CheckFeatureSupport", &[u64::from(device), 1, 0xB000, 8]), S_OK);
    let bytes = m.read_bytes(0xB000, 16).unwrap();
    assert_eq!((u32_in(&bytes, 0), u32_in(&bytes, 4)), (1, 0));
    assert!(bytes[8..].iter().all(|&b| b == 0xCC));
}
