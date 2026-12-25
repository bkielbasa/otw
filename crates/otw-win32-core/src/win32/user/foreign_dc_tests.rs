//! GetDC of another process's window (#2130).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::message_tests::Sparse;
use super::screen_tests::{end_process, process_with_window};

/// `ctx`'s call `name` in `dll` with `args`, on the thread of `memory`.
fn api(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap()
}

/// A memory DC with a 10x10 top-down 32-bit DIB section holding
/// `picture` (0x00RRGGBB, as Skia leaves an opaque frame).
fn dib_dc(ctx: &ApiContext, memory: &mut Sparse, picture: &[u32]) -> (u32, u32) {
    let header: Vec<u8> = [40u32, 10, (-10i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    let _ = memory.write_bytes(0x7000, &header);
    let dc = api(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[0]);
    let section = api(ctx, memory, "GDI32.dll", "CreateDIBSection", &[dc, 0x7000, 0, 0x7100, 0, 0]);
    assert_ne!(section, 0);
    let bits = memory.read_u32(0x7100).unwrap();
    let _ = memory.write_bytes(bits, &picture.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>());
    api(ctx, memory, "GDI32.dll", "SelectObject", &[dc, section]);
    (dc, bits)
}

fn surface_of(ctx: &ApiContext, hwnd: u32) -> Vec<u32> {
    ctx.shared.borrow().gdi.surfaces.get(&hwnd).unwrap().pixels.iter().map(|p| p & 0xFF_FFFF).collect()
}

#[test]
fn what_another_process_blits_through_getdc_shows_in_the_window() {
    // VS Code's GPU process composites without the GPU
    // (SoftwareOutputDeviceWinDirect): GetDC of the browser process's
    // window, BitBlt of the frame's damage from its DIB, ReleaseDC.
    // GetDC gave 0 for another process's window, and nothing was ever
    // drawn.
    let (browser, window) = process_with_window("OTW_Browser_2130", WS_POPUP | WS_VISIBLE, 0, "Code");
    let (gpu, _) = process_with_window("OTW_Gpu_2130", WS_POPUP, 0, "");
    let browser_pid = browser.shared.borrow().pid;
    let mut before = crate::win32::gfx::Surface::new(10, 10, 32);
    before.pixels.fill(0x00F0_F0F0);
    browser.shared.borrow_mut().gdi.surfaces.insert(window, before);
    let mut gpu_memory = Sparse(Default::default(), crate::win32::tid::first_thread(gpu.shared.borrow().pid));
    // The browser publishes its windows' sizes when it looks for messages.
    crate::win32::xmsg::take(&browser);

    // The first frame, whole: black at the top-left corner.
    let mut picture = vec![0x0012_3456u32; 100];
    picture[0] = 0;
    let (source, bits) = dib_dc(&gpu, &mut gpu_memory, &picture);
    let hdc = api(&gpu, &mut gpu_memory, "USER32.dll", "GetDC", &[window]);
    assert_ne!(hdc, 0, "a DC of another process's window");
    assert_eq!(api(&gpu, &mut gpu_memory, "GDI32.dll", "BitBlt", &[hdc, 0, 0, 10, 10, source, 0, 0, 0x00CC_0020]), 1);
    assert_eq!(api(&gpu, &mut gpu_memory, "USER32.dll", "ReleaseDC", &[window, hdc]), 1);
    // Nothing shows before the browser looks for messages.
    assert_eq!(surface_of(&browser, window)[5], 0xF0_F0F0);
    crate::win32::xmsg::take(&browser);
    assert_eq!(surface_of(&browser, window), picture, "the frame, its black pixel too");

    // The next frame's damage: two pixels apart. Only they change; the
    // pixels between them are the last frame's.
    let _ = gpu_memory.write_bytes(bits + 22 * 4, &0x00FF_0000u32.to_le_bytes());
    let _ = gpu_memory.write_bytes(bits + 77 * 4, &0x0000_FF00u32.to_le_bytes());
    let hdc = api(&gpu, &mut gpu_memory, "USER32.dll", "GetDC", &[window]);
    api(&gpu, &mut gpu_memory, "GDI32.dll", "BitBlt", &[hdc, 2, 2, 1, 1, source, 2, 2, 0x00CC_0020]);
    api(&gpu, &mut gpu_memory, "GDI32.dll", "BitBlt", &[hdc, 7, 7, 1, 1, source, 7, 7, 0x00CC_0020]);
    api(&gpu, &mut gpu_memory, "USER32.dll", "ReleaseDC", &[window, hdc]);
    // The browser painted a pixel of its own meanwhile, outside the damage.
    browser.shared.borrow_mut().gdi.surfaces.get_mut(&window).unwrap().pixels[99] = 0x00AB_CDEF;
    crate::win32::xmsg::take(&browser);
    picture[22] = 0x00FF_0000;
    picture[77] = 0x0000_FF00;
    picture[99] = 0x00AB_CDEF;
    assert_eq!(surface_of(&browser, window), picture);

    // A DC on which nothing was drawn sends nothing.
    let hdc = api(&gpu, &mut gpu_memory, "USER32.dll", "GetDC", &[window]);
    api(&gpu, &mut gpu_memory, "USER32.dll", "ReleaseDC", &[window, hdc]);
    assert!(crate::win32::kobj::with(|k| k.embed.take(browser_pid)).is_empty());
    end_process(&gpu);
    end_process(&browser);
}

#[test]
fn drawn_frame_is_the_rectangle_around_the_drawn_pixels() {
    let mut surface = crate::win32::gfx::Surface::new(4, 3, 32);
    surface.pixels.fill(0xFF00_0000 | 0x11);
    assert_eq!(crate::win32::embed::drawn_frame(&surface, 0x10), None);
    surface.pixels[4 + 1] = 0x22;
    surface.pixels[2 * 4 + 2] = 0;
    let frame = crate::win32::embed::drawn_frame(&surface, 0x10).unwrap();
    assert_eq!((frame.target, frame.source, frame.x, frame.y, frame.width, frame.height), (0x10, 0x10, 1, 1, 2, 2));
    assert_eq!(frame.pixels, [0x22, 0x11, 0x11, 0]);
}
