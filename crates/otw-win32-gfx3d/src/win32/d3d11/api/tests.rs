//! Tests of the device, the context, DXGI and the compiler's exports as programs call them.

use super::*;
use crate::win32::nt6::testing::{x64, x86, Sparse};

#[test]
fn its_dll_name_is_lowered_without_allocating() {
    // As the core's dispatch looks DLL names up (#390): every system
    // call asks whether D3D11 handles it.
    assert_eq!(crate::kernel::sized::TestHeap::counted(|| handles("D3D11.DLL", "D3D_Context_Draw")), (true, 0));
}

fn qi(ctx: &ApiContext, m: &mut Sparse, this: u32, iid: &str) -> (u64, u32) {
    let _ = m.write_bytes(0x9000, &com::guid_bytes(iid));
    let hr = call(ctx, m, "D3D_Texture2D_QueryInterface", &[u64::from(this), 0x9000, 0x9100]).unwrap().wide.unwrap();
    (hr, get_ptr(m, 0x9100))
}

#[test]
fn the_adapter_reports_its_driver_version_for_the_dxgi_device_only() {
    let (ctx, mut m) = x64();
    let adapter = singleton(&ctx, &mut m, Kind::Adapter);
    let mut check = |iid: &str| {
        let _ = m.write_bytes(0x9000, &com::guid_bytes(iid));
        let _ = m.write_u64(0x9100, 0);
        let hr = call(&ctx, &mut m, "D3D_Adapter_CheckInterfaceSupport", &[u64::from(adapter), 0x9000, 0x9100]).unwrap().wide.unwrap();
        (hr, m.read_u64(0x9100).unwrap_or(0))
    };
    assert_eq!(check(com::IDXGIDEVICE), (S_OK, DRIVER_VERSION));
    assert_eq!(check(com::ID3D11DEVICE).0, DXGI_ERROR_UNSUPPORTED);
}

#[test]
fn textures_and_swap_chains_past_what_may_be_made_are_refused() {
    // #351: CreateTexture2D took 16384 x 16384 x 2048 slices and
    // made every level at once; CreateTexture3D 16384 a side; a swap
    // chain any u32 size.
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    let texture = |m: &mut Sparse, kind: &str, fields: &[u32]| {
        let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
        let _ = m.write_bytes(0x8000, &bytes);
        let _ = m.write_u64(0x8100, 0xDEAD);
        let hr = call(&ctx, m, &format!("D3D_Device_Create{kind}"), &[u64::from(device), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
        (hr, get_ptr(m, 0x8100))
    };
    let rgba = format::R8G8B8A8_UNORM;
    assert_eq!(texture(&mut m, "Texture2D", &[64, 64, 1, 1, rgba, 1, 0, 0, 0x28, 0, 0]).0, S_OK);
    assert_eq!(texture(&mut m, "Texture2D", &[16384, 16384, 1, 2048, rgba, 1, 0, 0, 0x28, 0, 0]), (E_OUTOFMEMORY, 0));
    assert_eq!(texture(&mut m, "Texture3D", &[4096, 4096, 4, 1, rgba, 0, 0x28, 0, 0]), (E_INVALIDARG, 0));
    let factory = singleton(&ctx, &mut m, Kind::Factory);
    let chain = |m: &mut Sparse, width: u32, height: u32| {
        let mut desc = vec![0u8; 48];
        desc[0..4].copy_from_slice(&width.to_le_bytes());
        desc[4..8].copy_from_slice(&height.to_le_bytes());
        desc[8..12].copy_from_slice(&rgba.to_le_bytes());
        desc[28..32].copy_from_slice(&2u32.to_le_bytes());
        let _ = m.write_bytes(0x8000, &desc);
        let _ = m.write_u64(0x8100, 0xDEAD);
        let hr = call(&ctx, m, "D3D_Factory_CreateSwapChainForHwnd", &[u64::from(factory), u64::from(device), 0, 0x8000, 0, 0, 0x8100]).unwrap().wide.unwrap();
        (hr, get_ptr(m, 0x8100))
    };
    assert_eq!(chain(&mut m, 0x10_0000, 0x10_0000), (DXGI_ERROR_INVALID_CALL, 0));
    assert_eq!(chain(&mut m, 32, 32).0, S_OK);
}

#[test]
fn a_blob_is_made_in_the_programs_heap_or_not_at_all() {
    // #351: D3DCreateBlob(0xFFFFFFFF) made a buffer of 4 GiB to copy.
    let (ctx, mut m) = x64();
    let _ = m.write_u64(0x8100, 0xDEAD);
    assert_eq!(call(&ctx, &mut m, "D3DCreateBlob", &[0xFFFF_FFFF, 0x8100]).unwrap().wide.unwrap(), E_OUTOFMEMORY);
    assert_eq!(get_ptr(&mut m, 0x8100), 0);
    assert_eq!(call(&ctx, &mut m, "D3DCreateBlob", &[64, 0x8100]).unwrap().wide.unwrap(), S_OK);
    let blob = get_ptr(&mut m, 0x8100);
    assert!(matches!(object(&ctx, blob), Some(Object::Blob { size: 64, data }) if data != 0));
}

#[test]
fn direct3d_and_the_compilers_exports_reach_it_through_the_dll_registry() {
    // Direct3D 11 registers with the core (#401), and with it the D3D
    // compiler DLL's exports (their blobs are this device's objects;
    // the compiler itself, `d3dcompiler`, has no DLL entry of its
    // own). A 32-bit program's call runs the 64-bit code, popping its
    // own stack slots; a 64-bit one's goes with the other leaves; the
    // COM methods are entry points of every process image.
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let import = |name: &str| ImportName::ByName(name.into());
    for (dll, name, slots) in [
        ("d3dcompiler_47.dll", "D3DCompile", 11),
        ("D3DCompiler_43.dll", "D3DCreateBlob", 2),
        ("d3d11.dll", "D3D11CreateDevice", 10),
        ("dxgi.dll", "CreateDXGIFactory1", 2),
        ("dcomp.dll", "DCompositionCreateDevice", 3),
    ] {
        assert_eq!(crate::win32::arg_count(dll, &import(name)), Some(slots), "{dll}!{name}");
    }
    // The compiler DLL is not the device's: its D3D11CreateDevice is no leaf's.
    assert_eq!(crate::win32::dlls::registry::wide32_arg_count("d3dcompiler_47.dll", &import("D3D11CreateDevice")), None);

    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let outcome = SystemCalls::call(&ctx, &mut m, "d3dcompiler_47.dll", &import("D3DCreateBlob"), &Args::narrow(&[64, 0x8100]), 0).unwrap();
    assert_eq!((u64::from(outcome.value), outcome.arg_count), (S_OK, 2));
    let blob = m.read_u32(0x8100).unwrap();
    assert!(matches!(object(&ctx, blob), Some(Object::Blob { size: 64, .. })));

    let (ctx, mut m) = x64();
    assert_eq!(crate::win32::x64::arg_count(&ctx, "d3dcompiler_47.dll", &import("D3DCreateBlob")), Some(2));
    assert_eq!(crate::win32::x64::arg_count(&ctx, "d3d11.dll", &import("D3D11CreateDevice")), Some(10));
    let outcome = SystemCalls::call(&ctx, &mut m, "d3dcompiler_47.dll", &import("D3DCreateBlob"), &Args::from_wide(&[64, 0x8100], true), 0).unwrap();
    assert_eq!(outcome.wide, Some(S_OK));
    let blob = get_ptr(&mut m, 0x8100);
    assert!(matches!(object(&ctx, blob), Some(Object::Blob { size: 64, .. })));
    assert!(crate::win32::entry_points().iter().any(|(dll, name)| dll == "d3d11.dll" && name.starts_with("D3D_Device_")));
}

#[test]
fn d3d_disassemble_returns_the_listing_with_the_comments_asked_for() {
    // #376: a one-line summary was all D3DDisassemble gave.
    let (ctx, mut m) = x64();
    let code = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/ps_colour.dxbc");
    let _ = m.write_bytes(0x8000, code);
    let _ = m.write_bytes(0x8800, b"from a test\0");
    let _ = m.write_u64(0x8F00, 0xDEAD);
    let args = [0x8000, code.len() as u64, 0x44, 0x8800, 0x8F00];
    assert_eq!(call(&ctx, &mut m, "D3DDisassemble", &args).unwrap().wide.unwrap(), S_OK);
    let blob = get_ptr(&mut m, 0x8F00);
    let Some(Object::Blob { data, size }) = object(&ctx, blob) else { panic!("no blob") };
    let text = bytes(&mut m, data, size as usize);
    assert_eq!(text, b"// from a test\nps_4_0\ndcl_output o0.xyzw\ndcl_input_ps linear v1.xyzw\n  0: mov o0.xyzw, v1.xyzw\n  1: ret\n\0");
    let _ = m.write_bytes(0x8000, b"DXBCjunk");
    assert_eq!(call(&ctx, &mut m, "D3DDisassemble", &[0x8000, 8, 0, 0, 0x8F00]).unwrap().wide.unwrap(), E_FAIL);
    assert_eq!(get_ptr(&mut m, 0x8F00), 0);
}

#[test]
fn views_bound_past_a_stages_slots_are_ignored() {
    // #351: PSSetShaderResources(0xFFFFFFF0, 1, ...) grew the stage's
    // slots to 4 Gi.
    let (ctx, mut m) = x64();
    let (_, context) = create_device(&ctx, &mut m, 0);
    let _ = m.write_u64(0x8000, 0);
    let set = |m: &mut Sparse, start: u32| call(&ctx, m, "D3D_Context_PSSetShaderResources", &[u64::from(context), u64::from(start), 1, 0x8000]);
    set(&mut m, 5);
    set(&mut m, 0xFFFF_FFF0);
    set(&mut m, 128);
    assert_eq!(with_pipeline(&ctx, context, |pl| pl.ps.resources.len()), Some(6));
    let mut views = Vec::new();
    assert!(set_uavs(&ctx, &mut m, context, "CSUnorderedAccessViews", 0xFFFF_FFF0, 1, 0x8000, 0).is_empty());
    bind_uavs(&mut views, set_uavs(&ctx, &mut m, context, "CSUnorderedAccessViews", 3, 1, 0x8000, 0));
    assert_eq!(views.len(), 4);
}

#[test]
fn a_texture_has_a_dxgi_side_with_a_share_handle() {
    // ANGLE's pbuffer: the offscreen texture's IDXGIResource, for
    // GetSharedHandle; OpenSharedResource gives the texture back.
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    let texture = new_object(&ctx, &mut m, Object::Resource { kind: Kind::Texture2D, id: 7, desc: vec![0; 44] });
    let (hr, side) = qi(&ctx, &mut m, texture, com::IDXGIRESOURCE);
    assert_eq!(hr, S_OK);
    assert_ne!(side, texture);
    assert!(matches!(object(&ctx, side), Some(Object::DxgiResource { resource }) if resource == texture));
    let method = |name: &str| format!("{}{name}", com::prefix(Kind::DxgiResource));
    let value = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &method(name), args).unwrap().wide.unwrap();
    assert_eq!(value(&mut m, "GetSharedHandle", &[u64::from(side), 0x9200]), S_OK);
    let handle = get_ptr(&mut m, 0x9200);
    assert_eq!(handle, texture);
    // Back from the DXGI side, and from the handle.
    let (hr, back) = qi(&ctx, &mut m, side, com::ID3D11TEXTURE2D);
    assert_eq!((hr, back), (S_OK, texture));
    let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11TEXTURE2D));
    let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource", &[u64::from(device), u64::from(handle), 0x9000, 0x9300]).unwrap().wide.unwrap();
    assert_eq!((hr, get_ptr(&mut m, 0x9300)), (S_OK, texture));
    // The side holds the texture: releasing it lets the texture go
    // once the texture's own references are gone (1 + 1 + 1 given out).
    assert_eq!(value(&mut m, "Release", &[u64::from(side)]), 0);
    assert!(object(&ctx, side).is_none());
    let refs = ctx.shared.borrow().ext.get::<State>().objects.get(&texture).map(|(_, r)| *r);
    assert_eq!(refs, Some(3));
}

#[test]
fn a_texture_shared_with_a_keyed_mutex_has_one_that_is_always_free() {
    // Firefox's compositor checks texture sharing with a
    // D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX texture and uses its
    // IDXGIKeyedMutex without checking the QueryInterface (#192).
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    // D3D11Checks' texture: D3D11_TEXTURE2D_DESC field by field, 32x32
    // B8G8R8A8, render target and shader resource, MiscFlags
    // SHARED_NTHANDLE | SHARED_KEYEDMUTEX.
    let create = |m: &mut Sparse, misc: u32| {
        let fields = [32u32, 32, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x28, 0, misc];
        let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
        let _ = m.write_bytes(0x8000, &bytes);
        let hr = call(&ctx, m, "D3D_Device_CreateTexture2D", &[u64::from(device), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
        assert_eq!(hr, S_OK);
        get_ptr(m, 0x8100)
    };
    let texture = create(&mut m, 0x800 | MISC_SHARED_KEYEDMUTEX);
    let (hr, lock) = qi(&ctx, &mut m, texture, com::IDXGIKEYEDMUTEX);
    assert_eq!(hr, S_OK);
    assert!(matches!(object(&ctx, lock), Some(Object::KeyedMutex { resource }) if resource == texture));
    let method = |name: &str| format!("{}{name}", com::prefix(Kind::KeyedMutex));
    let value = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &method(name), args).unwrap().wide.unwrap();
    // Acquired with any key, at once, and released.
    assert_eq!(value(&mut m, "AcquireSync", &[u64::from(lock), 0, 10_000]), S_OK);
    assert_eq!(value(&mut m, "ReleaseSync", &[u64::from(lock), 1]), S_OK);
    assert_eq!(value(&mut m, "AcquireSync", &[u64::from(lock), 1, 0]), S_OK);
    // Its device, and the texture back from it.
    let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11DEVICE));
    assert_eq!(value(&mut m, "GetDevice", &[u64::from(lock), 0x9000, 0x9400]), S_OK);
    assert_eq!(get_ptr(&mut m, 0x9400), device);
    let (hr, back) = qi(&ctx, &mut m, lock, com::ID3D11TEXTURE2D);
    assert_eq!((hr, back), (S_OK, texture));
    assert_eq!(value(&mut m, "Release", &[u64::from(lock)]), 0);
    assert!(object(&ctx, lock).is_none());

    // A texture made without the flag has no lock.
    let plain = create(&mut m, 0x2); // SHARED
    assert_eq!(qi(&ctx, &mut m, plain, com::IDXGIKEYEDMUTEX), (E_NOINTERFACE, 0));
}

#[test]
fn a_device_has_a_multithread_lock_that_keeps_its_flag() {
    // Firefox asks its devices for ID3D10Multithread and protects
    // them (#192).
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    let ask = |m: &mut Sparse| {
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D10MULTITHREAD));
        let hr = call(&ctx, m, "D3D_Device_QueryInterface", &[u64::from(device), 0x9000, 0x9100]).unwrap().wide.unwrap();
        (hr, get_ptr(m, 0x9100))
    };
    let (hr, lock) = ask(&mut m);
    assert_eq!(hr, S_OK);
    assert!(matches!(object(&ctx, lock), Some(Object::Multithread { device: d, .. }) if d == device));
    let method = |name: &str| format!("{}{name}", com::prefix(Kind::Multithread));
    let value = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &method(name), args).unwrap().wide.unwrap();
    assert_eq!(value(&mut m, "SetMultithreadProtected", &[u64::from(lock), 1]), 0, "was off");
    assert_eq!(value(&mut m, "GetMultithreadProtected", &[u64::from(lock)]), 1);
    value(&mut m, "Enter", &[u64::from(lock)]);
    value(&mut m, "Leave", &[u64::from(lock)]);
    // The same lock again, and the device back from it.
    assert_eq!(ask(&mut m), (S_OK, lock));
    // Let go of entirely and asked for again: still protected (#391).
    let release = |m: &mut Sparse| value(m, "Release", &[u64::from(lock)]);
    while release(&mut m) > 0 {}
    let (_, again) = ask(&mut m);
    assert_eq!(value(&mut m, "GetMultithreadProtected", &[u64::from(again)]), 1);
    let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11DEVICE));
    let hr = call(&ctx, &mut m, "D3D_Multithread_QueryInterface", &[u64::from(lock), 0x9000, 0x9200]).unwrap().wide.unwrap();
    assert_eq!((hr, get_ptr(&mut m, 0x9200)), (S_OK, device));
}

#[test]
fn an_immediate_context_has_a_multithread_lock_too() {
    // MPC Video Renderer asks its context, not its device, and uses what
    // comes back unchecked (#2756).
    for (ctx, mut m) in [x64(), x86()] {
        let (device, context) = create_device(&ctx, &mut m, 0);
        let mut ask = |kind: Kind, of: u32, iid: &str| {
            let _ = m.write_bytes(0x9000, &com::guid_bytes(iid));
            let hr = call(&ctx, &mut m, &format!("{}QueryInterface", com::prefix(kind)), &[u64::from(of), 0x9000, 0x9100]).unwrap();
            (hr.wide.unwrap_or(u64::from(hr.value)), get_ptr(&mut m, 0x9100))
        };
        let (hr, lock) = ask(Kind::Context, context, com::ID3D10MULTITHREAD);
        assert_eq!(hr, S_OK);
        assert!(matches!(object(&ctx, lock), Some(Object::Multithread { .. })));
        assert_ne!(ask(Kind::Device, device, com::ID3D10MULTITHREAD).1, lock, "the device's is its own");
        assert_eq!(ask(Kind::Context, context, com::ID3D10MULTITHREAD), (S_OK, lock), "the same lock again");
        // (ID3D11DeviceContext.)
        assert_eq!(ask(Kind::Multithread, lock, "c0bfa96c-e089-44fb-8eaf-26f8796190da"), (S_OK, context), "the context back from it");
        let protect = format!("{}SetMultithreadProtected", com::prefix(Kind::Multithread));
        for was in [0, 1] {
            let outcome = call(&ctx, &mut m, &protect, &[u64::from(lock), 1]).unwrap();
            assert_eq!(outcome.wide.unwrap_or(u64::from(outcome.value)), was);
        }
    }
}

#[test]
fn a_child_of_one_of_several_devices_knows_its_own() {
    // Firefox makes a compositor device and a content device; ANGLE
    // refuses a swap chain's back buffer whose GetDevice is not its
    // device (EGL_BAD_PARAMETER, "Texture's device does not match"),
    // and WebRender fell back to software (#192).
    let (ctx, mut m) = x64();
    let (first, _) = create_device(&ctx, &mut m, 0);
    let (second, _) = create_device(&ctx, &mut m, 0);
    let get_device = |m: &mut Sparse, kind: Kind, child: u32| {
        let _ = m.write_u64(0x9500, 0);
        call(&ctx, m, &format!("{}GetDevice", com::prefix(kind)), &[u64::from(child), 0x9500]).unwrap();
        get_ptr(m, 0x9500)
    };
    for device in [first, second, first] {
        let fields = [8u32, 8, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x28, 0, 0];
        let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
        let _ = m.write_bytes(0x8000, &bytes);
        let hr = call(&ctx, &mut m, "D3D_Device_CreateTexture2D", &[u64::from(device), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
        assert_eq!(hr, S_OK);
        let texture = get_ptr(&mut m, 0x8100);
        assert_eq!(get_device(&mut m, Kind::Texture2D, texture), device);
        // Its views are the device's too.
        let hr = call(&ctx, &mut m, "D3D_Device_CreateRenderTargetView", &[u64::from(device), u64::from(texture), 0, 0x8200]).unwrap().wide.unwrap();
        assert_eq!(hr, S_OK);
        let view = get_ptr(&mut m, 0x8200);
        assert_eq!(get_device(&mut m, Kind::RenderTargetView, view), device);
    }
    // A swap chain made for the second device: its back buffer.
    let hr = create_swap_chain_at(&ctx, &mut m, second, (64, 32, format::B8G8R8A8_UNORM, 1, 0), 0x8300);
    assert_eq!(hr, S_OK);
    let chain = get_ptr(&mut m, 0x8300);
    let Some(Object::SwapChain(c)) = object(&ctx, chain) else { panic!("a swap chain") };
    assert_eq!(get_device(&mut m, Kind::Texture2D, c.buffer), second);
}

#[test]
fn view_descriptions_come_back_at_their_own_size() {
    // ANGLE's GetRTVSubresourceIndex reads an RTV's description into
    // a 20-byte D3D11_RENDER_TARGET_VIEW_DESC on its stack; 24 bytes
    // overwrote the stack cookie behind it (#192).
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    let fields = [16u32, 16, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x28 | 0x80, 0, 0];
    let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
    let _ = m.write_bytes(0x8000, &bytes);
    let hr = call(&ctx, &mut m, "D3D_Device_CreateTexture2D", &[u64::from(device), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
    assert_eq!(hr, S_OK);
    let texture = get_ptr(&mut m, 0x8100);
    for (create, kind, size) in [
        ("D3D_Device_CreateRenderTargetView", Kind::RenderTargetView, 20),
        ("D3D_Device_CreateShaderResourceView", Kind::ShaderResourceView, 24),
        ("D3D_Device_CreateDepthStencilView", Kind::DepthStencilView, 24),
        ("D3D_Device_CreateUnorderedAccessView", Kind::UnorderedAccessView, 20),
    ] {
        // Texture2D views of mip 0 (DSV: dimension 3, flags 0).
        let dimension: u32 = if kind == Kind::DepthStencilView { 3 } else { 4 };
        let format = if kind == Kind::DepthStencilView { format::D24_UNORM_S8_UINT } else { format::B8G8R8A8_UNORM };
        let mut desc = format.to_le_bytes().to_vec();
        desc.extend(dimension.to_le_bytes());
        desc.resize(size, 0);
        if kind == Kind::ShaderResourceView {
            desc[12..16].copy_from_slice(&1u32.to_le_bytes()); // MipLevels
        }
        let _ = m.write_bytes(0x8200, &desc);
        let hr = call(&ctx, &mut m, create, &[u64::from(device), u64::from(texture), 0x8200, 0x8300]).unwrap().wide.unwrap();
        assert_eq!(hr, S_OK, "{create}");
        let view = get_ptr(&mut m, 0x8300);
        let _ = m.write_bytes(0x8400, &[0xCC; 32]);
        let get = format!("{}GetDesc", com::prefix(kind));
        call(&ctx, &mut m, &get, &[u64::from(view), 0x8400]).unwrap();
        let back = m.read_bytes(0x8400, 32).unwrap();
        assert_eq!(&back[..size], &desc[..], "{kind:?}");
        assert!(back[size..].iter().all(|&b| b == 0xCC), "{kind:?} wrote past its {size} bytes");
    }
}

#[test]
fn a_shared_handle_opens_the_texture_on_device1() {
    // D3D11Checks::DoesTextureSharingWork: IDXGIResource1's
    // CreateSharedHandle, then ID3D11Device1::OpenSharedResource1
    // (#192).
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    let texture = new_object(&ctx, &mut m, Object::Resource { kind: Kind::Texture2D, id: 7, desc: vec![0; 44] });
    let (hr, side) = qi(&ctx, &mut m, texture, com::IDXGIRESOURCE1);
    assert_eq!(hr, S_OK);
    let side_call = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &format!("{}{name}", com::prefix(Kind::DxgiResource)), args).unwrap().wide.unwrap();
    assert_eq!(side_call(&mut m, "CreateSharedHandle", &[u64::from(side), 0, 0x8000_0000 | 1, 0, 0x9200]), S_OK);
    let handle = get_ptr(&mut m, 0x9200);
    assert_ne!(handle, 0);
    // The device answers as ID3D11Device1, itself.
    let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11DEVICE1));
    let hr = call(&ctx, &mut m, "D3D_Device_QueryInterface", &[u64::from(device), 0x9000, 0x9300]).unwrap().wide.unwrap();
    assert_eq!((hr, get_ptr(&mut m, 0x9300)), (S_OK, device));
    let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11RESOURCE));
    let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource1", &[u64::from(device), u64::from(handle), 0x9000, 0x9400]).unwrap().wide.unwrap();
    assert_eq!((hr, get_ptr(&mut m, 0x9400)), (S_OK, texture));
    // A handle it did not give out opens nothing.
    let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource1", &[u64::from(device), 0x1234, 0x9000, 0x9400]).unwrap().wide.unwrap();
    assert_eq!((hr, get_ptr(&mut m, 0x9400)), (E_INVALIDARG, 0));
}

#[test]
fn get_shader_hands_back_the_class_instances_set_with_it() {
    let (ctx, mut m) = x64();
    let (_, context) = create_device(&ctx, &mut m, 0);
    let instance = |m: &mut Sparse, name: &str| {
        let i = ClassInstance { linkage: 0, name: name.into(), index: 0, type_name: name.into(), data: [0; 4], created: false };
        new_object(&ctx, m, Object::ClassInstance(i))
    };
    let (a, b) = (instance(&mut m, "Lambert"), instance(&mut m, "Phong"));
    let refs = |va: u32| ctx.shared.borrow().ext.get::<State>().objects.get(&va).map(|(_, r)| *r);
    let method = |m: &mut Sparse, name: &str, args: &[u64]| {
        call(&ctx, m, &format!("{}{name}", com::prefix(Kind::Context)), args).unwrap().wide.unwrap()
    };
    // Slot 1 left empty.
    put_ptr(&mut m, 0x9400, a);
    put_ptr(&mut m, 0x9408, 0);
    put_ptr(&mut m, 0x9410, b);
    method(&mut m, "PSSetShader", &[u64::from(context), 0, 0x9400, 3]);
    // The context holds each one.
    assert_eq!((refs(a), refs(b)), (Some(2), Some(2)));
    // Room for four: all three slots, the instances with a reference.
    let _ = m.write_u32(0x9700, 4);
    method(&mut m, "PSGetShader", &[u64::from(context), 0x9500, 0x9600, 0x9700]);
    assert_eq!(m.read_u32(0x9700), Some(3));
    assert_eq!([0, 8, 16].map(|o| get_ptr(&mut m, 0x9600 + o)), [a, 0, b]);
    assert_eq!((refs(a), refs(b)), (Some(3), Some(3)));
    // Room for one: the first; the count is still all of them.
    put_ptr(&mut m, 0x9608, 0xdead);
    let _ = m.write_u32(0x9700, 1);
    method(&mut m, "PSGetShader", &[u64::from(context), 0x9500, 0x9600, 0x9700]);
    assert_eq!(m.read_u32(0x9700), Some(3));
    assert_eq!((get_ptr(&mut m, 0x9600), get_ptr(&mut m, 0x9608)), (a, 0xdead));
    assert_eq!((refs(a), refs(b)), (Some(4), Some(3)));
    // No array: just the count.
    let _ = m.write_u32(0x9700, 0);
    method(&mut m, "PSGetShader", &[u64::from(context), 0x9500, 0, 0x9700]);
    assert_eq!(m.read_u32(0x9700), Some(3));
    // Another stage has none; setting the shader without instances
    // clears them.
    method(&mut m, "VSGetShader", &[u64::from(context), 0x9500, 0x9600, 0x9700]);
    assert_eq!(m.read_u32(0x9700), Some(0));
    method(&mut m, "PSSetShader", &[u64::from(context), 0, 0, 0]);
    let _ = m.write_u32(0x9700, 4);
    method(&mut m, "PSGetShader", &[u64::from(context), 0x9500, 0x9600, 0x9700]);
    assert_eq!(m.read_u32(0x9700), Some(0));
    // ...and lets go of the instances it held.
    assert_eq!((refs(a), refs(b)), (Some(3), Some(2)));
}

fn context_call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, &format!("{}{name}", com::prefix(Kind::Context)), args).unwrap().wide.unwrap()
}

fn refs_of(ctx: &ApiContext, va: u32) -> Option<u32> {
    ctx.shared.borrow().ext.get::<State>().objects.get(&va).map(|(_, r)| *r)
}

/// IUnknown's methods (the same for every kind).
fn value_of(ctx: &ApiContext, m: &mut Sparse, this: u32, method: &str) -> u64 {
    call(ctx, m, &format!("{}{method}", com::prefix(Kind::VertexShader)), &[u64::from(this)]).unwrap().wide.unwrap()
}

fn shader(ctx: &ApiContext, m: &mut Sparse, kind: Kind) -> u32 {
    new_object(ctx, m, Object::Shader(kind, None, None))
}

#[test]
fn a_shader_released_after_binding_comes_back_from_get_shader() {
    // The common pattern: create, bind, Release at once.
    let (ctx, mut m) = x64();
    let (_, context) = create_device(&ctx, &mut m, 0);
    let vs = shader(&ctx, &mut m, Kind::VertexShader);
    context_call(&ctx, &mut m, "VSSetShader", &[u64::from(context), u64::from(vs), 0, 0]);
    assert_eq!(refs_of(&ctx, vs), Some(2));
    assert_eq!(value_of(&ctx, &mut m, vs, "Release"), 1);
    context_call(&ctx, &mut m, "VSGetShader", &[u64::from(context), 0x9500, 0, 0]);
    assert_eq!(get_ptr(&mut m, 0x9500), vs);
    assert_eq!(refs_of(&ctx, vs), Some(2));
    // The Get's reference given back, then the slot rebound: gone.
    assert_eq!(value_of(&ctx, &mut m, vs, "Release"), 1);
    let other = shader(&ctx, &mut m, Kind::VertexShader);
    context_call(&ctx, &mut m, "VSSetShader", &[u64::from(context), u64::from(other), 0, 0]);
    assert_eq!(refs_of(&ctx, vs), None);
    assert_eq!(refs_of(&ctx, other), Some(2));
    // Bound again in its own slot: no change.
    context_call(&ctx, &mut m, "VSSetShader", &[u64::from(context), u64::from(other), 0, 0]);
    assert_eq!(refs_of(&ctx, other), Some(2));
}

#[test]
fn every_slot_kind_holds_what_is_bound_until_unbound() {
    let (ctx, mut m) = x64();
    let (_, context) = create_device(&ctx, &mut m, 0);
    let c = u64::from(context);
    let buffer = |m: &mut Sparse| new_object(&ctx, m, Object::Resource { kind: Kind::Buffer, id: 0, desc: vec![0; 24] });
    let (cb, vb, ib, so) = (buffer(&mut m), buffer(&mut m), buffer(&mut m), buffer(&mut m));
    let layout = new_object(&ctx, &mut m, Object::InputLayout(Arc::new(Vec::new())));
    let blend = new_object(&ctx, &mut m, Object::Blend(BlendState::default(), Vec::new()));
    let depth = new_object(&ctx, &mut m, Object::DepthStencil(DepthStencilState::default(), Vec::new()));
    let raster = new_object(&ctx, &mut m, Object::Rasterizer(RasterizerState::default(), Vec::new()));
    let sampler = new_object(&ctx, &mut m, Object::Sampler(Sampler::default(), Vec::new()));
    let all = [cb, sampler, vb, ib, layout, so, blend, depth, raster];
    let bind = |m: &mut Sparse| {
        put_ptr(m, 0x9400, cb);
        context_call(&ctx, m, "PSSetConstantBuffers", &[c, 2, 1, 0x9400]);
        put_ptr(m, 0x9400, sampler);
        context_call(&ctx, m, "DSSetSamplers", &[c, 0, 1, 0x9400]);
        put_ptr(m, 0x9400, vb);
        let _ = m.write_u32(0x9410, 16);
        let _ = m.write_u32(0x9420, 0);
        context_call(&ctx, m, "IASetVertexBuffers", &[c, 1, 1, 0x9400, 0x9410, 0x9420]);
        context_call(&ctx, m, "IASetIndexBuffer", &[c, u64::from(ib), 42, 0]);
        context_call(&ctx, m, "IASetInputLayout", &[c, u64::from(layout)]);
        put_ptr(m, 0x9400, so);
        context_call(&ctx, m, "SOSetTargets", &[c, 1, 0x9400, 0]);
        context_call(&ctx, m, "OMSetBlendState", &[c, u64::from(blend), 0, u64::from(u32::MAX)]);
        context_call(&ctx, m, "OMSetDepthStencilState", &[c, u64::from(depth), 1]);
        context_call(&ctx, m, "RSSetState", &[c, u64::from(raster)]);
    };
    bind(&mut m);
    assert!(all.iter().all(|&va| refs_of(&ctx, va) == Some(2)), "{:?}", all.map(|va| refs_of(&ctx, va)));
    // The program lets go of all of them: the context still holds
    // each, and the Get methods hand them back.
    for va in all {
        value_of(&ctx, &mut m, va, "Release");
    }
    context_call(&ctx, &mut m, "PSGetConstantBuffers", &[c, 2, 1, 0x9500]);
    context_call(&ctx, &mut m, "DSGetSamplers", &[c, 0, 1, 0x9508]);
    context_call(&ctx, &mut m, "IAGetVertexBuffers", &[c, 1, 1, 0x9510, 0, 0]);
    context_call(&ctx, &mut m, "IAGetIndexBuffer", &[c, 0x9518, 0, 0]);
    context_call(&ctx, &mut m, "IAGetInputLayout", &[c, 0x9520]);
    context_call(&ctx, &mut m, "SOGetTargets", &[c, 1, 0x9528]);
    context_call(&ctx, &mut m, "OMGetBlendState", &[c, 0x9530, 0, 0]);
    context_call(&ctx, &mut m, "OMGetDepthStencilState", &[c, 0x9538, 0]);
    context_call(&ctx, &mut m, "RSGetState", &[c, 0x9540]);
    assert_eq!((0..9).map(|i| get_ptr(&mut m, 0x9500 + 8 * i)).collect::<Vec<_>>(), all.to_vec());
    for va in all {
        assert_eq!(value_of(&ctx, &mut m, va, "Release"), 1);
    }
    // Unbinding each lets it go.
    put_ptr(&mut m, 0x9400, 0);
    context_call(&ctx, &mut m, "PSSetConstantBuffers", &[c, 2, 1, 0x9400]);
    context_call(&ctx, &mut m, "DSSetSamplers", &[c, 0, 1, 0x9400]);
    context_call(&ctx, &mut m, "IASetVertexBuffers", &[c, 1, 1, 0x9400, 0x9410, 0x9420]);
    context_call(&ctx, &mut m, "IASetIndexBuffer", &[c, 0, 0, 0]);
    context_call(&ctx, &mut m, "IASetInputLayout", &[c, 0]);
    context_call(&ctx, &mut m, "SOSetTargets", &[c, 0, 0, 0]);
    context_call(&ctx, &mut m, "OMSetBlendState", &[c, 0, 0, u64::from(u32::MAX)]);
    context_call(&ctx, &mut m, "OMSetDepthStencilState", &[c, 0, 0]);
    context_call(&ctx, &mut m, "RSSetState", &[c, 0]);
    assert!(all.iter().all(|&va| refs_of(&ctx, va).is_none()), "{:?}", all.map(|va| refs_of(&ctx, va)));
}

#[test]
fn views_bound_hold_their_resources_and_clear_state_lets_go() {
    let (ctx, mut m) = x64();
    let (_, context) = create_device(&ctx, &mut m, 0);
    let c = u64::from(context);
    let texture = new_object(&ctx, &mut m, Object::Resource { kind: Kind::Texture2D, id: 3, desc: vec![0; 44] });
    ctx.shared.borrow_mut().ext.get_mut::<State>().resources.insert(3, Resource::new_buffer(Vec::new(), 0, 0));
    let view = |m: &mut Sparse, kind: Kind| {
        add_ref(&ctx, texture);
        new_object(&ctx, m, Object::View { kind, view: View::default(), resource: texture, desc: Vec::new() })
    };
    let rtv = view(&mut m, Kind::RenderTargetView);
    let dsv = view(&mut m, Kind::DepthStencilView);
    let srv = view(&mut m, Kind::ShaderResourceView);
    let uav = view(&mut m, Kind::UnorderedAccessView);
    let ps = shader(&ctx, &mut m, Kind::PixelShader);
    put_ptr(&mut m, 0x9400, rtv);
    context_call(&ctx, &mut m, "OMSetRenderTargets", &[c, 1, 0x9400, u64::from(dsv)]);
    put_ptr(&mut m, 0x9400, srv);
    context_call(&ctx, &mut m, "VSSetShaderResources", &[c, 0, 1, 0x9400]);
    put_ptr(&mut m, 0x9400, uav);
    context_call(&ctx, &mut m, "CSSetUnorderedAccessViews", &[c, 0, 1, 0x9400, 0]);
    context_call(&ctx, &mut m, "PSSetShader", &[c, u64::from(ps), 0, 0]);
    // The program keeps nothing but the device and its context.
    for va in [rtv, dsv, srv, uav, texture, ps] {
        value_of(&ctx, &mut m, va, "Release");
    }
    assert_eq!(refs_of(&ctx, texture), Some(4));
    assert!([rtv, dsv, srv, uav, ps].iter().all(|&va| refs_of(&ctx, va) == Some(1)));
    // Each view going lets go of the texture; the last one frees it.
    context_call(&ctx, &mut m, "ClearState", &[c]);
    assert!([rtv, dsv, srv, uav, ps, texture].iter().all(|&va| refs_of(&ctx, va).is_none()));
    assert!(!ctx.shared.borrow().ext.get::<State>().resources.contains_key(&3));
}

#[test]
fn the_device_and_context_going_away_unbind_what_the_context_held() {
    let (ctx, mut m) = x64();
    let (device, context) = create_device(&ctx, &mut m, 0);
    let vs = shader(&ctx, &mut m, Kind::VertexShader);
    context_call(&ctx, &mut m, "VSSetShader", &[u64::from(context), u64::from(vs), 0, 0]);
    value_of(&ctx, &mut m, vs, "Release");
    // The device alone going does not: the context still works.
    value_of(&ctx, &mut m, device, "Release");
    assert_eq!(refs_of(&ctx, vs), Some(1));
    value_of(&ctx, &mut m, context, "Release");
    assert_eq!(refs_of(&ctx, vs), None);
}

#[test]
fn the_dxgi_device_sets_an_event_once_the_queued_work_is_done() {
    // Firefox's GPU process: device->QueryInterface(IDXGIDevice2)
    // (result unchecked), CreateEvent, EnqueueSetEvent(event),
    // WaitForSingleObject(event, INFINITE). Without IDXGIDevice2 it
    // called through a null pointer (#206).
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    let (hr, dxgi) = qi(&ctx, &mut m, device, com::IDXGIDEVICE2);
    assert_eq!(hr, S_OK);
    let Some(Object::Device { dxgi: own, .. }) = object(&ctx, device) else { panic!("a device") };
    assert_eq!(dxgi, own);
    assert_eq!(qi(&ctx, &mut m, device, com::IDXGIDEVICE3).0, S_OK);
    let kernel32 = |m: &mut Sparse, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    let event = kernel32(&mut m, "CreateEventW", &[0, 1, 0, 0]);
    assert_ne!(event, 0);
    assert_eq!(kernel32(&mut m, "WaitForSingleObject", &[event, 0]), 0x102, "not set yet");
    let device_call = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &format!("{}{name}", com::prefix(Kind::DxgiDevice)), args).unwrap().wide.unwrap();
    assert_eq!(device_call(&mut m, "EnqueueSetEvent", &[u64::from(dxgi), u64::from(event)]), S_OK);
    assert_eq!(kernel32(&mut m, "WaitForSingleObject", &[event, 0]), 0, "set");
    // Offered memory is never discarded.
    let _ = m.write_u32(0xA000, 7);
    assert_eq!(device_call(&mut m, "ReclaimResources", &[u64::from(dxgi), 1, 0xA100, 0xA000]), S_OK);
    assert_eq!(m.read_u32(0xA000), Some(0));
}

#[test]
fn a_texture_opened_on_another_device_is_that_devices_over_the_same_pixels() {
    // Firefox's WebGL draws into a shared texture on ANGLE's device;
    // WebRender opens its NT handle on the compositor device and posts
    // it to an EGL stream, which ANGLE refuses unless the texture's
    // GetDevice is the compositor device: the canvas was black (#218).
    let (ctx, mut m) = x64();
    let (webgl, _) = create_device(&ctx, &mut m, 0);
    let (compositor, _) = create_device(&ctx, &mut m, 0);
    // BGRA 4x4, render target and shader resource, NTHANDLE | KEYEDMUTEX.
    let fields = [4u32, 4, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x28, 0, 0x900];
    let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
    let _ = m.write_bytes(0x8000, &bytes);
    let hr = call(&ctx, &mut m, "D3D_Device_CreateTexture2D", &[u64::from(webgl), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
    assert_eq!(hr, S_OK);
    let texture = get_ptr(&mut m, 0x8100);
    let (_, side) = qi(&ctx, &mut m, texture, com::IDXGIRESOURCE1);
    let side_call = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &format!("{}{name}", com::prefix(Kind::DxgiResource)), args).unwrap().wide.unwrap();
    assert_eq!(side_call(&mut m, "CreateSharedHandle", &[u64::from(side), 0, 0x8000_0000 | 1, 0, 0x9200]), S_OK);
    let handle = get_ptr(&mut m, 0x9200);
    let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11TEXTURE2D));
    let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource1", &[u64::from(compositor), u64::from(handle), 0x9000, 0x9400]).unwrap().wide.unwrap();
    assert_eq!(hr, S_OK);
    let opened = get_ptr(&mut m, 0x9400);
    assert_ne!(opened, texture);
    let get_device = |m: &mut Sparse, child: u32| {
        let _ = m.write_u64(0x9500, 0);
        call(&ctx, m, "D3D_Texture2D_GetDevice", &[u64::from(child), 0x9500]).unwrap();
        get_ptr(m, 0x9500)
    };
    assert_eq!(get_device(&mut m, opened), compositor);
    assert_eq!(get_device(&mut m, texture), webgl);
    // Both name the same storage, and the opened one has its keyed mutex.
    assert_eq!(resource_id(&ctx, opened), resource_id(&ctx, texture));
    let (hr, lock) = qi(&ctx, &mut m, opened, com::IDXGIKEYEDMUTEX);
    assert_eq!(hr, S_OK);
    assert!(matches!(object(&ctx, lock), Some(Object::KeyedMutex { resource }) if resource == opened));
    // On the device that made it, the handle opens the texture itself.
    let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11TEXTURE2D));
    let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource1", &[u64::from(webgl), u64::from(handle), 0x9000, 0x9600]).unwrap().wide.unwrap();
    assert_eq!((hr, get_ptr(&mut m, 0x9600)), (S_OK, texture));
    // The storage stays while either object is left.
    let id = resource_id(&ctx, texture).unwrap();
    let _ = call(&ctx, &mut m, &format!("{}Release", com::prefix(Kind::KeyedMutex)), &[u64::from(lock)]);
    let _ = side_call(&mut m, "Release", &[u64::from(side)]);
    let release_all = |m: &mut Sparse, va: u32| while call(&ctx, m, "D3D_Texture2D_Release", &[u64::from(va)]).unwrap().wide.unwrap() > 0 {};
    release_all(&mut m, texture);
    assert!(ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
    release_all(&mut m, opened);
    assert!(!ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
}

#[test]
fn wait_for_vblank_made_again_waits_for_the_same_blank() {
    // #2288: Firefox's vertical-blank thread comes off the CPU in
    // WaitForVBlank, and the call made again waited for the next blank,
    // and the next: Firefox drew nothing meanwhile, for seconds.
    for (ctx, mut m) in [x64(), x86()] {
        let output = singleton(&ctx, &mut m, Kind::Output);
        let args = [u64::from(output); 1];
        crate::win32::sync::blank::testing::goes_on_with_its_blank(&ctx, m.ptr_size(), &mut |memory| {
            let answer = call(&ctx, memory, "D3D_Output_WaitForVBlank", &args).expect("WaitForVBlank");
            assert_eq!(answer.wide.unwrap_or(u64::from(answer.value)), S_OK);
        });
    }
}

fn chain_call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, &format!("{}{name}", com::prefix(Kind::SwapChain)), args).unwrap().wide.unwrap()
}

#[test]
fn a_released_swap_chain_lets_go_of_its_back_buffer_and_device() {
    // #246: the chain's own reference on its back buffer was never
    // given back, so every back buffer of a chain stayed for good.
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    assert_eq!(create_swap_chain_at(&ctx, &mut m, device, (64, 32, format::B8G8R8A8_UNORM, 1, 0), 0x8300), S_OK);
    let chain = get_ptr(&mut m, 0x8300);
    // The chain holds its device.
    assert_eq!(refs_of(&ctx, device), Some(2));
    let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11TEXTURE2D));
    assert_eq!(chain_call(&ctx, &mut m, "GetBuffer", &[u64::from(chain), 0, 0x9000, 0x9100]), S_OK);
    let buffer = get_ptr(&mut m, 0x9100);
    let id = resource_id(&ctx, buffer).expect("the back buffer is a resource");
    let hr = call(&ctx, &mut m, "D3D_Device_CreateRenderTargetView", &[u64::from(device), u64::from(buffer), 0, 0x9200]).unwrap().wide.unwrap();
    assert_eq!(hr, S_OK);
    let view = get_ptr(&mut m, 0x9200);
    // The chain's, GetBuffer's and the view's.
    assert_eq!(refs_of(&ctx, buffer), Some(3));
    assert_eq!(chain_call(&ctx, &mut m, "Release", &[u64::from(chain)]), 0);
    assert_eq!(refs_of(&ctx, chain), None);
    assert_eq!(refs_of(&ctx, buffer), Some(2));
    assert_eq!(refs_of(&ctx, device), Some(1));
    // The program's references go: the texture and its pixels too.
    assert_eq!(value_of(&ctx, &mut m, buffer, "Release"), 1);
    assert!(ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
    assert_eq!(value_of(&ctx, &mut m, view, "Release"), 0);
    assert_eq!(refs_of(&ctx, buffer), None);
    assert!(!ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
}

#[test]
fn a_swap_chain_released_first_frees_its_back_buffer_at_once() {
    let (ctx, mut m) = x64();
    let (device, _) = create_device(&ctx, &mut m, 0);
    assert_eq!(create_swap_chain_at(&ctx, &mut m, device, (16, 16, format::B8G8R8A8_UNORM, 2, 0), 0x8300), S_OK);
    let chain = get_ptr(&mut m, 0x8300);
    let Some(Object::SwapChain(c)) = object(&ctx, chain) else { panic!("a swap chain") };
    let id = resource_id(&ctx, c.buffer).unwrap();
    assert_eq!(chain_call(&ctx, &mut m, "Release", &[u64::from(chain)]), 0);
    assert_eq!(refs_of(&ctx, c.buffer), None);
    assert!(!ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
    assert_eq!(refs_of(&ctx, device), Some(1));
}

#[test]
fn a_draw_runs_without_the_process_lock_over_the_resources_taken_out() {
    // Firefox's GPU process on the VM: one DrawIndexedInstanced of ten
    // seconds with the lock held, and its main thread could not answer
    // the browser in time (#233).
    let (ctx, _m) = x64();
    let (_lock, _hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "D3D_Context_Draw");
    let compile = |source: &str, target: &str| {
        let code = crate::win32::d3dcompiler::compile(source, &[], "main", target, 0).expect("compiles");
        Some(Arc::new(Shader::parse(&code).expect("parses")))
    };
    let mut pipeline = Pipeline {
        topology: 4,
        render_targets: [Some(View { resource: 4, format: format::R8G8B8A8_UNORM, dimension: 4, ..View::default() }), None, None, None, None, None, None, None],
        viewports: vec![[0.0, 0.0, 4.0, 4.0, 0.0, 1.0]],
        blend_factor: [1.0; 4],
        ..Pipeline::default()
    };
    pipeline.vs.shader = compile("float4 main(uint id : SV_VertexID) : SV_Position { return float4(id == 1 ? 3.0 : -1.0, id == 2 ? -3.0 : 1.0, 0.5, 1.0); }", "vs_4_0");
    pipeline.ps.shader = compile("float4 main() : SV_Target { return float4(1.0, 0.0, 0.0, 1.0); }", "ps_4_0");
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.ext.get_mut::<State>().pipelines.insert(5, pipeline);
        shared.ext.get_mut::<State>().resources.insert(4, Resource::new_texture(Texture::new(format::R8G8B8A8_UNORM, 4, 4, 1, 1, 1), 3));
        shared.ext.get_mut::<State>().resources.insert(9, Resource::new_buffer(vec![1, 2, 3], 0, 0));
    }
    run_draw(&ctx, 5, DrawCall::Vertices(3, 0, 1, 0));
    assert_eq!(crate::win32::slow::take_released(), [true], "drawn without the lock");
    assert!(crate::kernel::lock::holding(), "and the lock is back for the rest of the call");
    let shared = ctx.shared.borrow();
    assert!(!shared.ext.get::<State>().drawing);
    let mut ids: Vec<u32> = shared.ext.get::<State>().resources.keys().copied().collect();
    ids.sort();
    assert_eq!(ids, [4, 9], "the resources are back");
    let target = shared.ext.get::<State>().resources[&4].texture().unwrap();
    assert_eq!(target.data[0][..4], [255, 0, 0, 255], "drawn into");
    // A pipeline that is not there draws nothing, and takes nothing out.
    drop(shared);
    run_draw(&ctx, 6, DrawCall::Vertices(3, 0, 1, 0));
    assert!(crate::win32::slow::take_released().is_empty());
    assert_eq!(ctx.shared.borrow().ext.get::<State>().resources.len(), 2);
}

/// IDXGIOutput6::GetDesc1 writes DXGI_OUTPUT_DESC1 and nothing
/// after it: 144 bytes for a 32-bit program, 148 for a 64-bit one.
/// Four bytes more were 32-bit Firefox's stack cookie, and it
/// ended in __fastfail (#391).
#[test]
fn get_desc1_writes_no_more_than_dxgi_output_desc1() {
    for (bits, size) in [(32, 144u32), (64, 148)] {
        let (ctx, mut m) = if bits == 32 { x86() } else { x64() };
        let output = singleton(&ctx, &mut m, Kind::Output);
        let _ = m.write_bytes(0x8000, &[0xCC; 160]);
        let hr = call(&ctx, &mut m, "D3D_Output_GetDesc1", &[u64::from(output), 0x8000]).unwrap();
        assert_eq!(hr.wide.unwrap_or(u64::from(hr.value)), S_OK);
        let bytes = m.read_bytes(0x8000, 160).unwrap();
        assert!(bytes[size as usize..].iter().all(|&b| b == 0xCC), "{bits}-bit: written past {size}");
        // BitsPerColor, and the last float (MaxFullFrameLuminance).
        let after = if bits == 32 { 92 } else { 96 };
        assert_eq!(u32::from_le_bytes(bytes[after..after + 4].try_into().unwrap()), 8);
        assert_eq!(f32::from_le_bytes(bytes[size as usize - 4..size as usize].try_into().unwrap()), 270.0);
    }
}
