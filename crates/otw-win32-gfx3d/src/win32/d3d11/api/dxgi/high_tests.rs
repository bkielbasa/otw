//! DXGI's factory, adapter, output, DXGI device and swap chain take a
//! 64-bit program's pointers whole (#2028): their methods cut their whole
//! arguments (`p(N)`), so a swap chain's description, an IID, the adapter's
//! and the output's descriptions, the display modes and every out above
//! 4 GiB were read and written at their low halves (one at 0x8_0000_0000
//! at 0). Each method is called as the program calls it, every pointer at
//! 0x8_0000_0000 and up; an object's out is 8 bytes; nothing is written in
//! the low 64 KiB.
//!
//! The SDK's x64 layouts relied on: DXGI_ADAPTER_DESC1 { Description
//! WCHAR[128], VendorId 256, DeviceId 260, ..., three SIZE_Ts at 272,
//! AdapterLuid 296, Flags 304 }; DXGI_OUTPUT_DESC { DeviceName WCHAR[32],
//! DesktopCoordinates 64, AttachedToDesktop 80, Rotation 84, Monitor 88 },
//! 96 bytes, DXGI_OUTPUT_DESC1 its BitsPerColor at 96; DXGI_MODE_DESC
//! seven UINTs (Format at 16); DXGI_SWAP_CHAIN_DESC { BufferDesc 0,
//! SampleDesc 28, BufferUsage 36, BufferCount 40, OutputWindow 48,
//! Windowed 56, SwapEffect 60, Flags 64 }, 72 bytes;
//! DXGI_SWAP_CHAIN_FULLSCREEN_DESC's Windowed at 24.

use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn invoke(ctx: &ApiContext, m: &mut High, kind: Kind, this: u32, method: &str, args: &[u64]) -> u64 {
    let mut all = vec![u64::from(this)];
    all.extend(args);
    let outcome = super::super::call(ctx, m, &format!("{}{method}", com::prefix(kind)), &all).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// An object written 8 bytes at `at`.
fn object_at(m: &mut High, at: u64) -> u32 {
    let va = m.read_u64_at(at).unwrap();
    assert!(va != 0 && va < 1 << 32, "an object, written whole at {at:#x}: {va:#x}");
    va as u32
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[test]
fn the_factory_lists_its_adapters_and_their_descriptions_through_outs_above_4_gib() {
    let (ctx, mut m) = x64();
    let factory = singleton(&ctx, &mut m, Kind::Factory);
    // The first adapter into the heap's first 8 bytes; one past the last:
    // its out 0 in all 8 bytes.
    m.write_bytes_at(HEAP, &[0xEE; 16]).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "EnumAdapters1", &[0, HEAP]), S_OK);
    let adapter = object_at(&mut m, HEAP);
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "EnumAdapters", &[ADAPTERS.into(), HEAP + 8]), DXGI_ERROR_NOT_FOUND);
    assert_eq!(m.read_u64_at(HEAP + 8), Some(0));
    // By its LUID, by preference and the software one, the IID up there.
    m.write_bytes_at(HEAP + 0x100, &com::guid_bytes(com::IUNKNOWN)).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "EnumAdapterByLuid", &[adapter_luid(0), HEAP + 0x100, HEAP + 0x110]), S_OK);
    assert_eq!(object_at(&mut m, HEAP + 0x110), adapter);
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "EnumAdapterByGpuPreference", &[0, 0, HEAP + 0x100, HEAP + 0x118]), S_OK);
    assert_eq!(object_at(&mut m, HEAP + 0x118), adapter);
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "EnumWarpAdapter", &[HEAP + 0x100, HEAP + 0x120]), S_OK);
    object_at(&mut m, HEAP + 0x120);
    m.write_bytes_at(HEAP + 0x128, &[0xEE; 8]).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "GetWindowAssociation", &[HEAP + 0x128]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x128), Some(0));
    // The adapter's parent is the factory.
    assert_eq!(invoke(&ctx, &mut m, Kind::Adapter, adapter, "GetParent", &[HEAP + 0x100, HEAP + 0x130]), S_OK);
    assert_eq!(object_at(&mut m, HEAP + 0x130), factory);
    // DXGI_ADAPTER_DESC1: the description, the vendor, the LUID.
    assert_eq!(invoke(&ctx, &mut m, Kind::Adapter, adapter, "GetDesc1", &[HEAP + 0x200]), S_OK);
    let first: Vec<u8> = crate::win32::gpu::DESCRIPTION.encode_utf16().take(4).flat_map(u16::to_le_bytes).collect();
    assert_eq!(m.read_bytes_at(HEAP + 0x200, 8).unwrap(), first);
    assert_eq!(m.read_u32_at(HEAP + 0x200 + 256), Some(crate::win32::gpu::VENDOR));
    assert_eq!(m.read_u64_at(HEAP + 0x200 + 296), Some(adapter_luid(0)));
    // The driver version for IDXGIDevice, 8 bytes.
    m.write_bytes_at(HEAP + 0x400, &com::guid_bytes(com::IDXGIDEVICE)).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Adapter, adapter, "CheckInterfaceSupport", &[HEAP + 0x400, HEAP + 0x410]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x410), Some(DRIVER_VERSION));
    low_half_untouched(&m);
}

#[test]
fn the_output_writes_its_description_and_modes_whole() {
    let (ctx, mut m) = x64();
    let adapter = adapter_object(&ctx, &mut m, 0);
    m.write_bytes_at(HEAP, &[0xEE; 8]).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Adapter, adapter, "EnumOutputs", &[0, HEAP]), S_OK);
    let output = object_at(&mut m, HEAP);
    let (width, height) = screen(&ctx);
    // DXGI_OUTPUT_DESC at the start of a page up there.
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "GetDesc", &[HEAP + 0x1000]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x1000, 4).unwrap(), [b'\\', 0, b'\\', 0]);
    assert_eq!(m.read_bytes_at(HEAP + 0x1000 + 64, 16).unwrap(), words(&[0, 0, width, height]));
    assert_eq!(m.read_u64_at(HEAP + 0x1000 + 88), Some(0x0001_0001));
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "GetDesc1", &[HEAP + 0x1100]), S_OK);
    assert_eq!((m.read_u64_at(HEAP + 0x1100 + 88), m.read_u32_at(HEAP + 0x1100 + 96)), (Some(0x0001_0001), Some(8)));
    // How many modes, then the mode; DXGI_MODE_DESC1 has Stereo too.
    m.write_bytes_at(HEAP + 0x200, &words(&[0])).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "GetDisplayModeList", &[87, 0, HEAP + 0x200, 0]), S_OK);
    assert_eq!(m.read_u32_at(HEAP + 0x200), Some(1));
    m.write_bytes_at(HEAP + 0x300, &[0xEE; 32]).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "GetDisplayModeList1", &[87, 0, HEAP + 0x200, HEAP + 0x300]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x300, 32).unwrap(), words(&[width, height, 60, 1, 87, 0, 0, 0]));
    // The closest mode to one of no format: BGRA, read and written up there.
    m.write_bytes_at(HEAP + 0x400, &words(&[640, 480, 60, 1, 0, 0, 0])).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "FindClosestMatchingMode", &[HEAP + 0x400, HEAP + 0x500, 0]), S_OK);
    assert_eq!(m.read_u32_at(HEAP + 0x500 + 16), Some(format::B8G8R8A8_UNORM));
    m.write_bytes_at(HEAP + 0x400 + 16, &words(&[format::R8G8B8A8_UNORM])).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "FindClosestMatchingMode1", &[HEAP + 0x400, HEAP + 0x600, 0]), S_OK);
    assert_eq!(m.read_u32_at(HEAP + 0x600 + 16), Some(format::R8G8B8A8_UNORM));
    // The overlay and composition flags, the duplication's out.
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "CheckOverlaySupport", &[87, 0, HEAP + 0x700]), S_OK);
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "CheckOverlayColorSpaceSupport", &[87, 0, 0, HEAP + 0x704]), S_OK);
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "CheckHardwareCompositionSupport", &[HEAP + 0x708]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x700, 12).unwrap(), words(&[3, 1, 3]));
    m.write_bytes_at(HEAP + 0x710, &[0xEE; 8]).unwrap();
    let (warp, _) = super::super::create_device_on(&ctx, &mut m, 0, 1);
    assert_eq!(invoke(&ctx, &mut m, Kind::Output, output, "DuplicateOutput", &[u64::from(warp), HEAP + 0x710]), E_INVALIDARG);
    assert_eq!(m.read_u64_at(HEAP + 0x710), Some(0));
    low_half_untouched(&m);
}

#[test]
fn a_swap_chain_is_made_from_a_description_above_4_gib_and_answers_into_outs_there() {
    let (ctx, mut m) = x64();
    let (device, _) = super::super::create_device(&ctx, &mut m, 0);
    let factory = singleton(&ctx, &mut m, Kind::Factory);
    // DXGI_SWAP_CHAIN_DESC at the heap's start: 64x32 BGRA, two buffers,
    // no window, a frame latency waitable object.
    let mut desc = vec![0u8; 72];
    desc[..8].copy_from_slice(&words(&[64, 32]));
    desc[16..20].copy_from_slice(&format::B8G8R8A8_UNORM.to_le_bytes());
    desc[40..44].copy_from_slice(&2u32.to_le_bytes());
    desc[64..68].copy_from_slice(&0x40u32.to_le_bytes());
    m.write_bytes_at(HEAP, &desc).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "CreateSwapChain", &[device.into(), HEAP, HEAP + 0x100]), S_OK);
    let chain = object_at(&mut m, HEAP + 0x100);
    let call = |m: &mut High, method: &str, args: &[u64]| invoke(&ctx, m, Kind::SwapChain, chain, method, args);
    assert_eq!(call(&mut m, "GetDesc", &[HEAP + 0x200]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x200, 8).unwrap(), words(&[64, 32]));
    assert_eq!(m.read_u32_at(HEAP + 0x200 + 40), Some(2));
    assert_eq!(call(&mut m, "GetDesc1", &[HEAP + 0x300]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x300, 12).unwrap(), words(&[64, 32, format::B8G8R8A8_UNORM]));
    // The back buffer and the device, the IID up there.
    m.write_bytes_at(HEAP + 0x400, &com::guid_bytes(com::IUNKNOWN)).unwrap();
    assert_eq!(call(&mut m, "GetBuffer", &[0, HEAP + 0x400, HEAP + 0x410]), S_OK);
    let Some(Object::SwapChain(c)) = object(&ctx, chain) else { panic!("a swap chain") };
    assert_eq!(object_at(&mut m, HEAP + 0x410), c.buffer);
    assert_eq!(call(&mut m, "GetDevice", &[HEAP + 0x400, HEAP + 0x418]), S_OK);
    assert_eq!(object_at(&mut m, HEAP + 0x418), device);
    m.write_bytes_at(HEAP + 0x420, &[0xEE; 8]).unwrap();
    assert_eq!(call(&mut m, "GetBuffer", &[1, HEAP + 0x400, HEAP + 0x420]), DXGI_ERROR_INVALID_CALL);
    assert_eq!(m.read_u64_at(HEAP + 0x420), Some(0));
    // The state's outs: windowed, no output, no window.
    m.write_bytes_at(HEAP + 0x500, &[0xEE; 0x40]).unwrap();
    assert_eq!(call(&mut m, "GetFullscreenState", &[HEAP + 0x500, HEAP + 0x508]), S_OK);
    assert_eq!((m.read_u32_at(HEAP + 0x500), m.read_u64_at(HEAP + 0x508)), (Some(0), Some(0)));
    assert_eq!(call(&mut m, "GetHwnd", &[HEAP + 0x510]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x510), Some(0));
    assert_eq!(call(&mut m, "GetContainingOutput", &[HEAP + 0x518]), S_OK);
    object_at(&mut m, HEAP + 0x518);
    assert_eq!(call(&mut m, "GetFullscreenDesc", &[HEAP + 0x520]), S_OK);
    assert_eq!(m.read_u32_at(HEAP + 0x520 + 24), Some(1));
    // The counts, the latency, the size and the colour space's flag.
    assert_eq!(call(&mut m, "GetLastPresentCount", &[HEAP + 0x600]), S_OK);
    assert_eq!(call(&mut m, "GetMaximumFrameLatency", &[HEAP + 0x604]), S_OK);
    assert_eq!(call(&mut m, "GetSourceSize", &[HEAP + 0x608, HEAP + 0x60C]), S_OK);
    assert_eq!(call(&mut m, "CheckColorSpaceSupport", &[0, HEAP + 0x610]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x600, 20).unwrap(), words(&[0, 1, 64, 32, 1]));
    low_half_untouched(&m);
}

#[test]
fn the_dxgi_device_and_a_composition_swap_chain_take_their_pointers_whole() {
    let (ctx, mut m) = x64();
    let (device, _) = super::super::create_device(&ctx, &mut m, 0);
    let dxgi = new_object(&ctx, &mut m, Object::DxgiDevice { device });
    m.write_bytes_at(HEAP, &[0xEE; 0x20]).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::DxgiDevice, dxgi, "GetAdapter", &[HEAP]), S_OK);
    assert_eq!(object_at(&mut m, HEAP), adapter_object(&ctx, &mut m, 0));
    assert_eq!(invoke(&ctx, &mut m, Kind::DxgiDevice, dxgi, "GetGPUThreadPriority", &[HEAP + 8]), S_OK);
    assert_eq!(invoke(&ctx, &mut m, Kind::DxgiDevice, dxgi, "GetMaximumFrameLatency", &[HEAP + 12]), S_OK);
    // (count, resources, &discarded[count]): none discarded.
    assert_eq!(invoke(&ctx, &mut m, Kind::DxgiDevice, dxgi, "ReclaimResources", &[2, 0, HEAP + 16]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 8, 16).unwrap(), words(&[0, 3, 0, 0]));
    // DXGI_SWAP_CHAIN_DESC1 { 32, 16, BGRA, .., BufferCount 2 at 28 } up
    // there, the chain written 8 bytes.
    let factory = singleton(&ctx, &mut m, Kind::Factory);
    let mut desc = vec![0u8; 48];
    desc[..12].copy_from_slice(&words(&[32, 16, format::B8G8R8A8_UNORM]));
    desc[28..32].copy_from_slice(&2u32.to_le_bytes());
    m.write_bytes_at(HEAP + 0x100, &desc).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "CreateSwapChainForComposition", &[device.into(), HEAP + 0x100, 0, HEAP + 0x200]), S_OK);
    let chain = object_at(&mut m, HEAP + 0x200);
    assert!(matches!(object(&ctx, chain), Some(Object::SwapChain(c)) if (c.width, c.height, c.hwnd) == (32, 16, 0)));
    // A description of no size: refused, the out 0 in all 8 bytes.
    m.write_bytes_at(HEAP + 0x300, &[0; 48]).unwrap();
    m.write_bytes_at(HEAP + 0x400, &[0xEE; 8]).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "CreateSwapChainForComposition", &[device.into(), HEAP + 0x300, 0, HEAP + 0x400]), DXGI_ERROR_INVALID_CALL);
    assert_eq!(m.read_u64_at(HEAP + 0x400), Some(0));
    low_half_untouched(&m);
}

/// D3D11CreateDevice given an adapter above 4 GiB whose low half is OTW's
/// software adapter (Round 19 of #2028): none of OTW's adapters, so the
/// device is made as for any other (the display adapter, OTW's choice),
/// not on the software one; that adapter itself still gives its device.
#[test]
fn a_device_given_an_adapter_above_4_gib_is_not_made_on_its_low_half() {
    let (ctx, mut m) = x64();
    let factory = singleton(&ctx, &mut m, Kind::Factory);
    assert_eq!(invoke(&ctx, &mut m, Kind::Factory, factory, "EnumAdapters", &[1, HEAP]), S_OK);
    let software = object_at(&mut m, HEAP);
    let device_adapter = |m: &mut High, adapter: u64| {
        let (device, level, context) = (HEAP + 0x10, HEAP + 0x18, HEAP + 0x20);
        let hr = super::super::call(&ctx, m, "D3D11CreateDevice", &[adapter, 0, 0, 0x20, 0, 0, 7, device, level, context]).unwrap();
        assert_eq!(hr.wide.unwrap_or(u64::from(hr.value)), S_OK);
        match object(&ctx, object_at(m, device)) {
            Some(Object::Device { adapter, .. }) => adapter,
            _ => panic!("a device"),
        }
    };
    assert_eq!(device_adapter(&mut m, (1 << 32) | u64::from(software)), 0, "the display adapter");
    assert_eq!(device_adapter(&mut m, u64::from(software)), 1, "the software adapter");
    low_half_untouched(&m);
}
