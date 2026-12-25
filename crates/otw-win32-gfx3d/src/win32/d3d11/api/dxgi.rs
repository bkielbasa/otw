//! DXGI: the factory, adapter and output, the swap chain and Present into the window.

use super::*;

// ── DXGI ────────────────────────────────────────────────────────────────

/// The adapters DXGI lists.
const ADAPTERS: u32 = 2;

fn write_wide(memory: &mut dyn GuestMemory, at: u32, text: &str, capacity: usize) {
    let mut units: Vec<u16> = text.encode_utf16().take(capacity - 1).collect();
    units.resize(capacity, 0);
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes(at, &bytes);
}

/// The adapters' LUIDs: distinct and the same for the whole run.
pub(super) fn adapter_luid(index: u32) -> u64 {
    0x4F_5457 + u64::from(index)
}

/// The adapters' shared system memory: half the memory, as Windows
/// reports it for its Basic Render Driver (8587180032 of 16 GB, #1821).
pub(super) fn shared_memory(total: Option<u64>) -> u64 {
    total.unwrap_or(2 << 30) / 2
}

/// DXGI_ADAPTER_DESC(1/2/3) of adapter `index` (0 the display one, 1 the
/// software one, as Windows without a GPU lists them, #1821): its three
/// memory sizes are SIZE_Ts (8 bytes for a 64-bit program, 4 for a 32-bit
/// one). `version` 0 to 3 is the structure's number less one (DESC3's
/// flags are DXGI_ADAPTER_FLAG3's).
pub(super) fn adapter_desc(memory: &mut dyn GuestMemory, at: u32, version: u32, index: u32) {
    let p = ptr(memory);
    // After the description, the IDs (16 bytes), the sizes and the LUID.
    let sizes = 272;
    let luid = sizes + 3 * p;
    let flags = luid + 8;
    let size = match version {
        0 => flags,
        1 => flags + 4,
        _ => flags + 12,
    };
    let size = size.next_multiple_of(p);
    let _ = memory.write_bytes(at, &vec![0u8; size as usize]);
    // The adapter the device manager lists too (`gpu`).
    write_wide(memory, at, crate::win32::gpu::DESCRIPTION, 128);
    let _ = memory.write_u32(at + 256, crate::win32::gpu::VENDOR); // Microsoft
    let _ = memory.write_u32(at + 260, crate::win32::gpu::DEVICE); // Basic Render Driver
    // A 32-bit program's SIZE_T holds 4 GB at most.
    let shared = shared_memory(crate::platform::load::memory().map(|(total, _)| total)).min(if p == 8 { u64::MAX } else { u64::from(u32::MAX) });
    let _ = memory.write_ptr(at + sizes + 2 * p, shared);
    let _ = memory.write_bytes(at + luid, &adapter_luid(index).to_le_bytes());
    let software = index == 1;
    if version >= 1 {
        let flag = match version {
            1 | 2 => u32::from(software) * 2, // DXGI_ADAPTER_FLAG_SOFTWARE
            // ACG compatible, monitored and non-monitored fences, and software
            _ => 0x2C | u32::from(software) * 2,
        };
        let _ = memory.write_u32(at + flags, flag);
    }
    if version >= 2 {
        // Instruction-level preemption, graphics and compute.
        let _ = memory.write_u32(at + flags + 4, 4);
        let _ = memory.write_u32(at + flags + 8, 4);
    }
}

/// Milliseconds from `now` (ms) to the next vertical blank of a 60 Hz
/// display: 1 to 16, never 0.
pub fn vblank_wait(now: u64) -> u32 {
    let period = 16;
    (period - now % period).clamp(1, period) as u32
}

fn screen(ctx: &ApiContext) -> (u32, u32) {
    let (w, h) = ctx.shared.borrow().gui.screen;
    (w.max(1) as u32, h.max(1) as u32)
}

pub(super) fn client_size(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    if crate::win32::xmsg::other_process(ctx, hwnd).is_some() {
        let (w, h) = crate::win32::embed::geometry_of(hwnd).map_or((1, 1), |g| g.client);
        return (w.max(1) as u32, h.max(1) as u32);
    }
    let shared = ctx.shared.borrow();
    shared.gui.window(hwnd).map(crate::win32::user::client_size).map_or((1, 1), |(w, h)| (w.max(1) as u32, h.max(1) as u32))
}

/// The back buffer of a swap chain: a render-target texture.
pub(super) fn back_buffer(ctx: &ApiContext, memory: &mut dyn GuestMemory, width: u32, height: u32, format: u32) -> u32 {
    let texture = Texture::new(format, width, height, 1, 1, 1);
    let resource = Resource {
        data: Data::Texture(texture),
        dimension: 3,
        usage: 0,
        bind: 0x20 | 0x8, // RENDER_TARGET | SHADER_RESOURCE
        cpu_access: 0,
        misc: 0,
        stride: 0,
        samples: 1,
        filled: 0,
        counter: 0,
    };
    let id = new_resource(ctx, resource);
    let mut desc = vec![0u8; 44];
    for (i, v) in [width, height, 1, 1, format, 1, 0, 0, 0x28, 0, 0].iter().enumerate() {
        desc[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    new_object(ctx, memory, Object::Resource { kind: Kind::Texture2D, id, desc })
}

/// DXGI_SWAP_CHAIN_DESC: width, height, format, buffer count and window
/// (BufferDesc 28 bytes, SampleDesc 8, BufferUsage, BufferCount at 40,
/// then OutputWindow: at 48 for a 64-bit program, 44 for a 32-bit one).
pub(super) fn swap_chain_desc(memory: &mut dyn GuestMemory, at: u32) -> (u32, u32, u32, u32, u32) {
    swap_chain_desc_at(memory, u64::from(at))
}

/// [`swap_chain_desc`] at a whole address (#2084).
pub(super) fn swap_chain_desc_at(memory: &mut dyn GuestMemory, at: u64) -> (u32, u32, u32, u32, u32) {
    let desc = bytes_at(memory, at, 72);
    let hwnd = if ptr(memory) == 8 { le32(&desc, 48) } else { le32(&desc, 44) };
    (le32(&desc, 0), le32(&desc, 4), le32(&desc, 16), le32(&desc, 40), hwnd)
}

/// DXGI_SWAP_CHAIN_DESC's Flags: after the window, Windowed and
/// SwapEffect (at 64 for a 64-bit program, 56 for a 32-bit one).
pub(super) fn swap_chain_desc_flags(memory: &mut dyn GuestMemory, at: u32) -> u32 {
    swap_chain_desc_flags_at(memory, u64::from(at))
}

/// [`swap_chain_desc_flags`] at a whole address (#2084).
pub(super) fn swap_chain_desc_flags_at(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    let desc = bytes_at(memory, at, 72);
    if ptr(memory) == 8 { le32(&desc, 64) } else { le32(&desc, 56) }
}

/// A swap chain for a window: (width, height, format, buffer count, window).
/// Whether a swap chain's buffers may be `width` by `height`: D3D11's
/// 16384 a side (#351; they were any u32, made at once).
pub(super) fn swap_chain_fits(width: u32, height: u32) -> bool {
    width <= 16384 && height <= 16384
}

pub(super) fn create_swap_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, desc: (u32, u32, u32, u32, u32), out: u32) -> u64 {
    create_swap_chain_at(ctx, memory, device, desc, u64::from(out))
}

/// [`create_swap_chain`] into an out at a whole address (#2084).
pub(super) fn create_swap_chain_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, desc: (u32, u32, u32, u32, u32), out: u64) -> u64 {
    let (width, height, format, count, hwnd) = desc;
    let format = if format::is_known(format) { format } else { format::B8G8R8A8_UNORM };
    let (cw, ch) = client_size(ctx, hwnd);
    let (width, height) = (if width == 0 { cw } else { width }, if height == 0 { ch } else { height });
    if !swap_chain_fits(width, height) {
        put_ptr_at(memory, out, 0);
        return DXGI_ERROR_INVALID_CALL;
    }
    let buffer = making(ctx, device_of(ctx, device), || back_buffer(ctx, memory, width, height, format));
    // The chain's reference on its device, given back with the chain.
    add_ref(ctx, device);
    let chain = SwapChain { device, hwnd, buffer, width, height, format, count, presents: 0, alpha: 0, surface: 0, waitable: None };
    let va = new_object(ctx, memory, Object::SwapChain(chain));
    put_ptr_at(memory, out, va);
    S_OK
}

/// DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.
const FRAME_LATENCY_WAITABLE_OBJECT: u32 = 0x40;

/// The swap chain at `out` (made with S_OK) takes its DXGI_SWAP_CHAIN_FLAG
/// `flags`: with FRAME_LATENCY_WAITABLE_OBJECT a frame latency semaphore
/// at 1 (OBS Studio's preview, #1965). Gives back `hr`.
pub(super) fn with_flags(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, flags: u32, hr: u64) -> u64 {
    with_flags_at(ctx, memory, u64::from(out), flags, hr)
}

/// [`with_flags`] with the out at a whole address (#2084).
pub(super) fn with_flags_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, flags: u32, hr: u64) -> u64 {
    if hr != S_OK || flags & FRAME_LATENCY_WAITABLE_OBJECT == 0 {
        return hr;
    }
    let this = crate::win32::GuestMemoryAt::read_ptr_at(memory, out).unwrap_or(0) as u32;
    let pid = ctx.shared.borrow().pid;
    let object = crate::win32::kobj::Object::Semaphore { count: 1, max: i32::MAX as u32 };
    let Some(semaphore) = crate::win32::kobj::with(|k| k.create(pid, object)) else {
        return hr;
    };
    if let Some((Object::SwapChain(c), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
        c.waitable = Some(Waitable { semaphore, latency: 1 });
    }
    hr
}

/// `count` more frames may be queued, on `waitable`'s semaphore: one for
/// a Present, the rise for a higher maximum latency.
fn frames_free(ctx: &ApiContext, waitable: Option<Waitable>, count: u32) {
    if let Some(w) = waitable.filter(|_| count > 0) {
        let pid = ctx.shared.borrow().pid;
        let _ = crate::win32::kobj::with(|k| k.release_semaphore(pid, w.semaphore, count));
    }
}

/// The swap chain let go of its semaphore (its last Release).
pub(super) fn drop_waitable(ctx: &ApiContext, waitable: Option<Waitable>) {
    if let Some(w) = waitable {
        let pid = ctx.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.close(pid, w.semaphore));
    }
}

/// A swap chain no window shows, only DirectComposition (#206): for
/// the device (or its DXGI side) `device`, as the DXGI_SWAP_CHAIN_DESC1
/// at `desc_at` asks, into `out`.
pub(super) fn composition_swap_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, desc_at: u32, out: u32) -> u64 {
    let Some(device) = device_of(ctx, device) else {
        put_ptr(memory, out, 0);
        return E_INVALIDARG;
    };
    let desc = bytes(memory, desc_at, 48);
    let (width, height) = (le32(&desc, 0), le32(&desc, 4));
    if width == 0 || height == 0 {
        put_ptr(memory, out, 0);
        return DXGI_ERROR_INVALID_CALL;
    }
    let hr = create_swap_chain(ctx, memory, device, (width, height, le32(&desc, 8), le32(&desc, 28), 0), out);
    let hr = with_flags(ctx, memory, out, le32(&desc, 44), hr);
    let chain = get_ptr(memory, out);
    if let Some((Object::SwapChain(c), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&chain) {
        c.alpha = le32(&desc, 40);
    }
    hr
}

/// Show the back buffer in the window.
pub(super) fn present(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32) -> u64 {
    let Some(Object::SwapChain(chain)) = object(ctx, this) else { return E_INVALIDARG };
    let Some(id) = resource_id(ctx, chain.buffer) else { return E_FAIL };
    // Shown at once: the frame is off the queue.
    frames_free(ctx, chain.waitable, 1);
    if chain.hwnd == 0 {
        // A composition swap chain: its visuals' targets show it.
        if let Some((Object::SwapChain(chain), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
            chain.presents += 1;
        }
        composition::presented(ctx, this);
        return S_OK;
    }
    let picture = {
        let shared = ctx.shared.borrow();
        let Some(texture) = shared.ext.get::<State>().resources.get(&id).and_then(Resource::texture) else { return E_FAIL };
        pipeline::picture(texture)
    };
    show(ctx, memory, chain.hwnd, chain.width as i32, chain.height as i32, &picture, false);
    if let Some((Object::SwapChain(chain), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
        chain.presents += 1;
    }
    S_OK
}

/// Draw a picture (0RGB; with `alpha`, premultiplied 0xAARRGGBB: a
/// DirectComposition target's, #288) into `hwnd`'s client area: through
/// a DC on it, or, for a window that shows in another process's (or is
/// one), as a frame for that process (`embed`, #206).
pub(super) fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, width: i32, height: i32, picture: &[u32], alpha: bool) {
    if let Some((pid, target, x, y)) = crate::win32::embed::route(ctx, hwnd) {
        let frame = crate::win32::embed::Frame { target, source: hwnd, x, y, width, height, pixels: picture.to_vec(), alpha };
        crate::win32::embed::post(pid, frame);
        return;
    }
    let user = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    };
    let hdc = user(memory, "GetDC", &[hwnd]);
    if hdc != 0 {
        crate::win32::gdi::draw_frame_alpha(ctx, memory, hdc, width, height, picture, alpha);
        user(memory, "ReleaseDC", &[hwnd, hdc]);
    }
}

pub(super) fn dxgi(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match (kind, method) {
        (_, "GetParent") => {
            // (iid, &parent): the factory above an adapter, the adapter
            // above a device or output.
            let parent = match kind {
                Kind::Adapter | Kind::SwapChain => singleton(ctx, memory, Kind::Factory),
                Kind::DxgiDevice => match object(ctx, this) {
                    Some(Object::DxgiDevice { device }) => adapter_object(ctx, memory, device_adapter(ctx, device)),
                    _ => singleton(ctx, memory, Kind::Adapter),
                },
                Kind::Output => singleton(ctx, memory, Kind::Adapter),
                _ => {
                    put_ptr(memory, p(2), 0);
                    return E_NOINTERFACE;
                }
            };
            query(ctx, memory, parent, p(1), p(2))
        }
        (Kind::Factory, "EnumAdapters" | "EnumAdapters1") => {
            if p(1) >= ADAPTERS {
                put_ptr(memory, p(2), 0);
                return DXGI_ERROR_NOT_FOUND;
            }
            let adapter = adapter_object(ctx, memory, p(1));
            give(ctx, memory, p(2), adapter);
            S_OK
        }
        // (index, GPU preference, iid, &adapter): the preference changes
        // nothing, Windows without a GPU lists the same two.
        (Kind::Factory, "EnumAdapterByGpuPreference") => {
            if p(1) >= ADAPTERS {
                put_ptr(memory, p(4), 0);
                return DXGI_ERROR_NOT_FOUND;
            }
            let adapter = adapter_object(ctx, memory, p(1));
            query(ctx, memory, adapter, p(3), p(4))
        }
        // (LUID, iid, &adapter): the LUID is one 64-bit argument for a
        // 64-bit caller and two stack slots for a 32-bit one.
        (Kind::Factory, "EnumAdapterByLuid") => {
            let (luid, iid, out) = if ptr(memory) == 8 {
                (a.get(1).copied().unwrap_or(0), p(2), p(3))
            } else {
                (u64::from(p(1)) | u64::from(p(2)) << 32, p(3), p(4))
            };
            match (0..ADAPTERS).find(|&index| adapter_luid(index) == luid) {
                Some(index) => {
                    let adapter = adapter_object(ctx, memory, index);
                    query(ctx, memory, adapter, iid, out)
                }
                None => {
                    put_ptr(memory, out, 0);
                    DXGI_ERROR_NOT_FOUND
                }
            }
        }
        // (iid, &adapter): the software adapter.
        (Kind::Factory, "EnumWarpAdapter") => {
            let adapter = adapter_object(ctx, memory, 1);
            query(ctx, memory, adapter, p(1), p(2))
        }
        (Kind::Factory, "GetCreationFlags") => 0,
        (Kind::Factory, "MakeWindowAssociation" | "RegisterOcclusionStatusWindow" | "RegisterStereoStatusWindow") => S_OK,
        (Kind::Factory, "GetWindowAssociation") => {
            put_ptr(memory, p(1), 0);
            S_OK
        }
        (Kind::Factory, "CreateSwapChain") => {
            // (device, desc, &swap chain)
            let Some(device) = device_of(ctx, p(1)) else { return E_INVALIDARG };
            let desc = swap_chain_desc(memory, p(2));
            let hr = create_swap_chain(ctx, memory, device, desc, p(3));
            let flags = swap_chain_desc_flags(memory, p(2));
            with_flags(ctx, memory, p(3), flags, hr)
        }
        (Kind::Factory, "CreateSwapChainForHwnd") => {
            // (device, hwnd, desc1, fullscreen desc, output, &swap chain)
            let Some(device) = device_of(ctx, p(1)) else { return E_INVALIDARG };
            // DXGI_SWAP_CHAIN_DESC1: width, height, format, stereo,
            // samples (2), usage, buffer count, ...
            let desc = bytes(memory, p(3), 48);
            let hr = create_swap_chain(ctx, memory, device, (le32(&desc, 0), le32(&desc, 4), le32(&desc, 8), le32(&desc, 28), p(2)), p(6));
            // (Flags at 44.)
            with_flags(ctx, memory, p(6), le32(&desc, 44), hr)
        }
        (Kind::Factory, "IsCurrent") => 1,
        (Kind::Factory, "IsWindowedStereoEnabled") => 0,
        (Kind::Factory, "CreateSoftwareAdapter") => {
            put_ptr(memory, p(2), 0);
            DXGI_ERROR_UNSUPPORTED
        }
        // (device, desc1, output, &swap chain): a swap chain no window
        // shows, only a DirectComposition visual (#206).
        (Kind::Factory, "CreateSwapChainForComposition") => composition_swap_chain(ctx, memory, p(1), p(2), p(4)),
        (Kind::Factory, "CreateSwapChainForCoreWindow") => {
            put_ptr(memory, p(5), 0);
            DXGI_ERROR_UNSUPPORTED
        }
        (Kind::Adapter, "EnumOutputs") => {
            // The software adapter has none.
            if p(1) != 0 || adapter_index(ctx, this) != 0 {
                put_ptr(memory, p(2), 0);
                return DXGI_ERROR_NOT_FOUND;
            }
            let output = singleton(ctx, memory, Kind::Output);
            give(ctx, memory, p(2), output);
            S_OK
        }
        (Kind::Adapter, "GetDesc" | "GetDesc1" | "GetDesc2" | "GetDesc3") => {
            let version = match method {
                "GetDesc" => 0,
                "GetDesc1" => 1,
                "GetDesc2" => 2,
                _ => 3,
            };
            adapter_desc(memory, p(1), version, adapter_index(ctx, this));
            S_OK
        }
        // (iid, &user-mode driver version): Windows answers for the DXGI
        // and Direct3D 10 device interfaces (ANGLE asks with IDXGIDevice
        // and logs an error without it) and not for Direct3D 11's.
        (Kind::Adapter, "CheckInterfaceSupport") => {
            let iid = bytes(memory, p(1), 16);
            let known = [com::IDXGIDEVICE, "9b7e4c0f-342c-4106-a19f-4f2704f689f0"];
            if !known.iter().any(|g| iid == com::guid_bytes(g)) {
                return DXGI_ERROR_UNSUPPORTED;
            }
            if p(2) != 0 {
                let _ = memory.write_u64(p(2), DRIVER_VERSION);
            }
            S_OK
        }
        (Kind::Output, "GetDesc") => {
            let (w, h) = screen(ctx);
            // DXGI_OUTPUT_DESC: name, desktop rectangle, attached,
            // rotation, then the HMONITOR (a pointer).
            let _ = memory.write_bytes(p(1), &vec![0u8; 88 + ptr(memory) as usize]);
            write_wide(memory, p(1), "\\\\.\\DISPLAY1", 32);
            for (i, v) in [0, 0, w, h, 1, 1].iter().enumerate() {
                let _ = memory.write_u32(p(1) + 64 + i as u32 * 4, *v);
            }
            let _ = memory.write_ptr(p(1) + 88, 0x0001_0001);
            S_OK
        }
        (Kind::Output, "GetDisplayModeList") => {
            // (format, flags, &count, modes): the screen's mode.
            let (count_at, modes) = (p(3), p(4));
            if modes == 0 {
                let _ = memory.write_u32(count_at, 1);
            } else if u32_at(memory, count_at) >= 1 {
                let (w, h) = screen(ctx);
                for (i, v) in [w, h, 60, 1, p(1), 0, 0].iter().enumerate() {
                    let _ = memory.write_u32(modes + i as u32 * 4, *v);
                }
                let _ = memory.write_u32(count_at, 1);
            }
            S_OK
        }
        (Kind::Output, "FindClosestMatchingMode") => {
            let (w, h) = screen(ctx);
            let format = u32_at(memory, p(1) + 16);
            for (i, v) in [w, h, 60, 1, if format == 0 { format::B8G8R8A8_UNORM } else { format }, 0, 0].iter().enumerate() {
                let _ = memory.write_u32(p(2) + i as u32 * 4, *v);
            }
            S_OK
        }
        (Kind::Output, "WaitForVBlank") => {
            // Firefox's vertical-blank thread calls this in a loop as its
            // clock: it must wait for the (60 Hz) blank, as DwmFlush does,
            // or the thread spins a processor.
            // The blank is when DWM shows what was presented.
            composition::compose_due(ctx, memory, true);
            let now = ctx.shared.borrow().ticks();
            let wait = vblank_wait(now);
            crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName("Sleep".into()), &[wait], 0);
            S_OK
        }
        (Kind::Output, "ReleaseOwnership") => S_OK,
        // IDXGIOutput1: DXGI_MODE_DESC1 has a Stereo BOOL after
        // DXGI_MODE_DESC's seven UINTs.
        (Kind::Output, "GetDisplayModeList1") => {
            let (count_at, modes) = (p(3), p(4));
            if modes == 0 {
                let _ = memory.write_u32(count_at, 1);
            } else if u32_at(memory, count_at) >= 1 {
                let (w, h) = screen(ctx);
                for (i, v) in [w, h, 60, 1, p(1), 0, 0, 0].iter().enumerate() {
                    let _ = memory.write_u32(modes + i as u32 * 4, *v);
                }
                let _ = memory.write_u32(count_at, 1);
            }
            S_OK
        }
        (Kind::Output, "FindClosestMatchingMode1") => {
            let (w, h) = screen(ctx);
            let format = u32_at(memory, p(1) + 16);
            for (i, v) in [w, h, 60, 1, if format == 0 { format::B8G8R8A8_UNORM } else { format }, 0, 0, 0].iter().enumerate() {
                let _ = memory.write_u32(p(2) + i as u32 * 4, *v);
            }
            S_OK
        }
        (Kind::Output, "DuplicateOutput" | "DuplicateOutput1") => {
            put_ptr(memory, if method == "DuplicateOutput" { p(2) } else { p(5) }, 0);
            DXGI_ERROR_UNSUPPORTED
        }
        // IDXGIOutput2, 3, 4 (#391): DirectComposition shows swap chains
        // as overlays of RGB formats; there are no YUV overlay planes, so
        // Firefox's video swap chains are BGRA.
        (Kind::Output, "SupportsOverlays") => 1,
        (Kind::Output, "CheckOverlaySupport") => {
            // (format, device, &DXGI_OVERLAY_SUPPORT_FLAG): DIRECT, SCALING.
            let flags = if matches!(p(1), format::B8G8R8A8_UNORM | format::R8G8B8A8_UNORM) { 1 | 2 } else { 0 };
            let _ = memory.write_u32(p(3), flags);
            S_OK
        }
        (Kind::Output, "CheckOverlayColorSpaceSupport") => {
            // (format, colour space, device, &flags): sRGB (G22 P709) BGRA.
            let flags = u32::from(matches!(p(1), format::B8G8R8A8_UNORM | format::R8G8B8A8_UNORM) && p(2) == 0);
            let _ = memory.write_u32(p(4), flags);
            S_OK
        }
        // IDXGIOutput6: DXGI_OUTPUT_DESC1 is DXGI_OUTPUT_DESC, then bits
        // per colour, colour space, the primaries, white point and
        // luminances: an 8-bit sRGB monitor.
        (Kind::Output, "GetDesc1") => {
            let (w, h) = screen(ctx);
            let at = p(1);
            // DXGI_OUTPUT_DESC1: DXGI_OUTPUT_DESC (its HMONITOR a
            // pointer), then BitsPerColor, ColorSpace and eleven floats:
            // 144 bytes for a 32-bit program, which has it on its stack
            // with a /GS cookie right after (#391).
            let after = 88 + ptr(memory);
            let _ = memory.write_bytes(at, &vec![0u8; after as usize + 52]);
            write_wide(memory, at, "\\\\.\\DISPLAY1", 32);
            for (i, v) in [0, 0, w, h, 1, 1].iter().enumerate() {
                let _ = memory.write_u32(at + 64 + i as u32 * 4, *v);
            }
            let _ = memory.write_ptr(at + 88, 0x0001_0001);
            let _ = memory.write_u32(at + after, 8);
            let _ = memory.write_u32(at + after + 4, 0);
            for (i, v) in [0.64f32, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290, 0.5, 270.0, 270.0].iter().enumerate() {
                let _ = memory.write_u32(at + after + 8 + i as u32 * 4, v.to_bits());
            }
            S_OK
        }
        // (&DXGI_HARDWARE_COMPOSITION_SUPPORT_FLAGS): composition scales
        // in full screen and windowed.
        (Kind::Output, "CheckHardwareCompositionSupport") => {
            let _ = memory.write_u32(p(1), 1 | 2);
            S_OK
        }
        (Kind::Output, _) => E_NOTIMPL,
        (Kind::DxgiDevice, "GetAdapter") => {
            let device = device_of(ctx, this).unwrap_or(0);
            let adapter = adapter_object(ctx, memory, device_adapter(ctx, device));
            give(ctx, memory, p(1), adapter);
            S_OK
        }
        (Kind::DxgiDevice, "CreateSurface") => E_NOTIMPL,
        (Kind::DxgiDevice, "QueryResourceResidency" | "SetGPUThreadPriority" | "SetMaximumFrameLatency") => S_OK,
        (Kind::DxgiDevice, "GetGPUThreadPriority") => {
            let _ = memory.write_u32(p(1), 0);
            S_OK
        }
        (Kind::DxgiDevice, "GetMaximumFrameLatency") => {
            let _ = memory.write_u32(p(1), 3);
            S_OK
        }
        // Memory is never taken back from an offered resource.
        (Kind::DxgiDevice, "OfferResources" | "Trim") => S_OK,
        // (count, resources, &discarded[count]): none was discarded.
        (Kind::DxgiDevice, "ReclaimResources") => {
            if p(3) != 0 {
                for i in 0..p(1).min(4096) {
                    let _ = memory.write_u32(p(3) + 4 * i, 0);
                }
            }
            S_OK
        }
        // (event): set once the work queued so far is done. Every draw has
        // run by the time its call returns, so now. Firefox's GPU process
        // waits for it (INFINITE) after each frame, and called it on the
        // null pointer the refused QueryInterface left (#206).
        (Kind::DxgiDevice, "EnqueueSetEvent") => {
            crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName("SetEvent".into()), &[p(1)], 0);
            S_OK
        }
        (Kind::SwapChain, _) => swap_chain(ctx, memory, method, this, a),
        _ => {
            if trace() {
                eprintln!("[d3d] {kind:?}.{method}: not implemented");
            }
            E_NOTIMPL
        }
    }
}

fn swap_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let Some(Object::SwapChain(chain)) = object(ctx, this) else { return E_INVALIDARG };
    match method {
        "GetDevice" => query(ctx, memory, chain.device, p(1), p(2)),
        "Present" | "Present1" => present(ctx, memory, this),
        "GetBuffer" => {
            if p(1) != 0 {
                put_ptr(memory, p(3), 0);
                return DXGI_ERROR_INVALID_CALL;
            }
            query(ctx, memory, chain.buffer, p(2), p(3))
        }
        "SetFullscreenState" => {
            if p(1) != 0 {
                0x887A_0022 // DXGI_ERROR_NOT_CURRENTLY_AVAILABLE
            } else {
                S_OK
            }
        }
        "GetFullscreenState" => {
            if p(1) != 0 {
                let _ = memory.write_u32(p(1), 0);
            }
            put_ptr(memory, p(2), 0);
            S_OK
        }
        "GetDesc" => {
            // The window (and what follows it) at 48 for a 64-bit
            // program, at 44 for a 32-bit one.
            let wide = ptr(memory) == 8;
            let mut desc = vec![0u8; if wide { 72 } else { 60 }];
            for (i, v) in [chain.width, chain.height, 60, 1, chain.format, 0, 0, 1, 0, 0x20, chain.count.max(1)].iter().enumerate() {
                desc[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            let window = if wide { 48 } else { 44 };
            desc[window..window + 4].copy_from_slice(&chain.hwnd.to_le_bytes());
            let windowed = window + ptr(memory) as usize;
            desc[windowed..windowed + 4].copy_from_slice(&1u32.to_le_bytes());
            let _ = memory.write_bytes(p(1), &desc);
            S_OK
        }
        "GetDesc1" => {
            let mut desc = vec![0u8; 48];
            for (i, v) in [chain.width, chain.height, chain.format, 0, 1, 0, 0x20, chain.count.max(1)].iter().enumerate() {
                desc[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            let _ = memory.write_bytes(p(1), &desc);
            S_OK
        }
        "GetHwnd" => {
            put_ptr(memory, p(1), chain.hwnd);
            S_OK
        }
        "ResizeBuffers" => {
            // (count, width, height, format, flags): 0 keeps (or, for the
            // size, follows the window).
            let (cw, ch) = client_size(ctx, chain.hwnd);
            let width = if p(2) == 0 { cw } else { p(2) };
            let height = if p(3) == 0 { ch } else { p(3) };
            let format = if p(4) == 0 || !format::is_known(p(4)) { chain.format } else { p(4) };
            if !swap_chain_fits(width, height) {
                return DXGI_ERROR_INVALID_CALL;
            }
            if let Some(id) = resource_id(ctx, chain.buffer) {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(resource) = shared.ext.get_mut::<State>().resources.get_mut(&id) {
                    resource.data = Data::Texture(Texture::new(format, width, height, 1, 1, 1));
                }
                if let Some((Object::Resource { desc, .. }, _)) = shared.ext.get_mut::<State>().objects.get_mut(&chain.buffer) {
                    desc[0..4].copy_from_slice(&width.to_le_bytes());
                    desc[4..8].copy_from_slice(&height.to_le_bytes());
                    desc[16..20].copy_from_slice(&format.to_le_bytes());
                }
                if let Some((Object::SwapChain(c), _)) = shared.ext.get_mut::<State>().objects.get_mut(&this) {
                    c.width = width;
                    c.height = height;
                    c.format = format;
                    if p(1) != 0 {
                        c.count = p(1);
                    }
                }
            }
            S_OK
        }
        "ResizeTarget" | "SetBackgroundColor" | "SetRotation" => S_OK,
        "GetContainingOutput" | "GetRestrictToOutput" => {
            let output = singleton(ctx, memory, Kind::Output);
            give(ctx, memory, p(1), output);
            S_OK
        }
        "GetFrameStatistics" => DXGI_ERROR_FRAME_STATISTICS_DISJOINT,
        "GetLastPresentCount" => {
            let _ = memory.write_u32(p(1), chain.presents);
            S_OK
        }
        "GetFullscreenDesc" => {
            let _ = memory.write_bytes(p(1), &[0u8; 28]);
            let _ = memory.write_u32(p(1) + 24, 1);
            S_OK
        }
        "IsTemporaryMonoSupported" => 0,
        "GetBackgroundColor" | "GetRotation" | "GetCoreWindow" => E_NOTIMPL,
        // IDXGISwapChain2, 3, 4 (#391): Firefox's DCSurfaceVideo sets its
        // video swap chain's colour space.
        "SetSourceSize" | "SetMatrixTransform" | "SetHDRMetaData" => S_OK,
        // The frame latency (#1965, `flw1965`): only a swap chain made
        // with FRAME_LATENCY_WAITABLE_OBJECT has one, 1 to start; any
        // but 0 is taken (17 too), and a rise lets that many more frames
        // be queued at once. A lower one takes none back.
        "SetMaximumFrameLatency" => {
            let Some(w) = chain.waitable else { return DXGI_ERROR_INVALID_CALL };
            if p(1) == 0 {
                return DXGI_ERROR_INVALID_CALL;
            }
            frames_free(ctx, chain.waitable, p(1).saturating_sub(w.latency));
            if let Some((Object::SwapChain(c), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
                c.waitable = Some(Waitable { latency: p(1), ..w });
            }
            S_OK
        }
        "GetMaximumFrameLatency" => {
            let Some(w) = chain.waitable else { return DXGI_ERROR_INVALID_CALL };
            if p(1) != 0 {
                let _ = memory.write_u32(p(1), w.latency);
            }
            S_OK
        }
        // A new handle each time, to the one semaphore; the program
        // closes it. NULL without the flag.
        "GetFrameLatencyWaitableObject" => {
            let Some(w) = chain.waitable else { return 0 };
            let pid = ctx.shared.borrow().pid;
            crate::win32::kobj::with(|k| k.duplicate(pid, w.semaphore, pid, None)).map_or(0, u64::from)
        }
        "GetSourceSize" => {
            if p(1) != 0 {
                let _ = memory.write_u32(p(1), chain.width);
            }
            if p(2) != 0 {
                let _ = memory.write_u32(p(2), chain.height);
            }
            S_OK
        }
        "GetMatrixTransform" => DXGI_ERROR_INVALID_CALL,
        "GetCurrentBackBufferIndex" => 0,
        // (colour space, &DXGI_SWAP_CHAIN_COLOR_SPACE_SUPPORT_FLAG):
        // PRESENT for the ones composition knows.
        "CheckColorSpaceSupport" => {
            if p(2) != 0 {
                let _ = memory.write_u32(p(2), u32::from(super::super::video::ColorSpace::from_dxgi(p(1)).is_some()));
            }
            S_OK
        }
        "SetColorSpace1" => if super::super::video::ColorSpace::from_dxgi(p(1)).is_some() { S_OK } else { E_INVALIDARG },
        // (count, width, height, format, flags, node masks, queues): as
        // ResizeBuffers.
        "ResizeBuffers1" => swap_chain(ctx, memory, "ResizeBuffers", this, &a[..a.len().min(6)]),
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod latency_tests;
