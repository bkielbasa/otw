//! Tests of what the screen shows: see-through windows, frames copied, OpenGL layers and the screen DC.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{Reads, gdi};

#[test]
fn what_is_behind_a_see_through_window_goes_in_before_it() {
    // Issue #288, the desktop's order: windows back to front, their GL
    // layers and the background where no window is left for the end.
    // A see-through popup must be blended over them, so they go in
    // first. A 6x1 screen: background 0x111111; a window at 0..4 whose
    // whole surface is covered by its layer (0x0000AA, deferred); a
    // glass popup at 2..6 whose surface is black (alpha 0).
    let mut background = Surface::new(6, 1, 24);
    background.pixels.fill(0x11_1111);
    let mut frame = Surface::new(6, 1, 24);
    frame.pixels.fill(0xDE_AD00); // last frame's
    let back = Rect::new(0, 0, 4, 1);
    let layer = LayerShot { pixels: std::sync::Arc::new(vec![0x0000_00AA; 4]), x: 0, y: 0, width: 4, height: 1, region: Region::from_rect(Rect::new(0, 0, 4, 1)), alpha: false, translucent: false, changes: Default::default() };
    let drawn = vec![back];
    let mut layers = vec![(layer, 0, 0, drawn.len())];
    let popup = [Rect::new(2, 0, 6, 1)];
    put_behind(&mut frame, &background, &popup, &drawn, &drawn, &mut layers);
    assert!(layers.is_empty(), "drawn now, not again at the end");
    assert_eq!(frame.pixels, [0xAA, 0xAA, 0xAA, 0xAA, 0x11_1111, 0x11_1111]);
    // Then the popup is blended: what is behind shows through it.
    let mut surface = Surface::with_alpha(4, 1);
    surface.pixels = vec![0, 0, 0x8000_0000, 0xFF12_3456];
    let look = crate::win32::see_through::Look::Glass { client: surface.bounds(), inner: None, backdrop: None };
    crate::win32::see_through::blend_surface(&mut frame, &surface, 2, 0, &Region::from_rect(surface.bounds()), &look);
    // (Black glass at 2 and 3: the layer behind; 0x11 at 127/255 = 8.)
    assert_eq!(frame.pixels, [0xAA, 0xAA, 0xAA, 0xAA, 0x08_0808, 0x12_3456]);
}

#[test]
fn a_big_frame_is_copied_in_bands_as_one_row_at_a_time_would() {
    // A 1080p frame is copied on several processors (#202): every row
    // in its place, offset and clipped as the small copy does.
    let (fw, fh) = (700, 500);
    let frame: Vec<u32> = (0..fw * fh).map(|i| 0xFF00_0000 | i as u32).collect();
    let mut surface = Surface::new(800, 600, 32);
    let clip = Region::from_rect(Rect::new(0, 0, 800, 590)).subtract_rect(&Rect::new(100, 100, 120, 105));
    copy_frame(&mut surface, &clip, 30, 20, fw, fh, &frame, false);
    for y in 0..600 {
        for x in 0..800 {
            let inside = (30..30 + fw).contains(&x) && (20..20 + fh).contains(&y) && y < 590 && !((100..120).contains(&x) && (100..105).contains(&y));
            let want = if inside { ((y - 20) * fw + (x - 30)) as u32 } else { 0 };
            assert_eq!(surface.pixels[(y * 800 + x) as usize], want, "({x}, {y})");
        }
    }
}

#[test]
fn a_frame_is_copied_by_rows_inside_the_clip_without_alpha() {
    // SwapBuffers' frame (#164): 4x3 ARGB pixels to (1, 1) of a 6x5
    // surface, clipped to x < 4 and with a hole at (2, 2).
    let mut surface = Surface::new(6, 5, 32);
    surface.pixels.iter_mut().for_each(|p| *p = 0x0012_3456);
    let frame: Vec<u32> = (0..12).map(|i| 0xFF00_0000 | i).collect();
    let clip = Region::from_rect(Rect::new(0, 0, 4, 5)).subtract_rect(&Rect::new(2, 2, 3, 3));
    copy_frame(&mut surface, &clip, 1, 1, 4, 3, &frame, false);
    let at = |x: i32, y: i32| surface.pixels[(y * 6 + x) as usize];
    assert_eq!((at(1, 1), at(2, 1), at(3, 1)), (0, 1, 2), "the top row, alpha dropped");
    assert_eq!(at(4, 1), 0x0012_3456, "outside the clip");
    assert_eq!(at(2, 2), 0x0012_3456, "the hole");
    assert_eq!((at(1, 2), at(3, 2)), (4, 6));
    assert_eq!((at(1, 3), at(3, 3)), (8, 10));
    assert_eq!(at(0, 1), 0x0012_3456, "left of the frame");
    assert_eq!(at(1, 4), 0x0012_3456, "below the frame");
}

/// A 1100x800 top-level window with a 1024x768 GL child at (20, 10),
/// and a DC of the child.
fn gl_window(ctx: &ApiContext) -> (u32, u32, u32) {
    let (top, child) = (0x1_0010, 0x1_0020);
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.windows.push(crate::win32::GuestWindow { hwnd: top, width: 1100, height: 800, style: 0x8000_0000, visible: true, ..Default::default() });
    shared.gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: top, x: 20, y: 10, width: 1024, height: 768, style: 0x4000_0000, visible: true, ..Default::default() });
    crate::win32::user::ensure_surface(&mut shared, top);
    let dc = shared.gdi.new_dc(DcTarget::Window { hwnd: child, client: true, paint: None });
    (top, child, dc)
}

#[test]
fn a_big_gl_frame_is_a_layer_copied_without_the_process_lock() {
    // SwapBuffers of VLC's 1080p frame copied 8 MB into the window's
    // surface with vlc.exe's lock held (#214): now into a buffer of
    // the window's layer, with the lock given up, and the desktop
    // draws the layer over the surface.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (top, _, dc) = gl_window(&ctx);
    let (w, h) = (1024, 768);
    let frame: Vec<u32> = (0..w * h).map(|i| 0xFF00_0000 | i as u32).collect();
    let (_lock, _hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "SwapBuffers");
    crate::win32::slow::take_released();
    assert_eq!(present_layer(&ctx, &mut memory, dc, w, h, &frame), Some(true));
    assert_eq!(crate::win32::slow::take_released(), [true], "copied with the lock given up");
    let background = sys_color(15);
    {
        let shared = ctx.shared.borrow();
        let layer = shown_layer(&shared, top).expect("a layer");
        assert_eq!((layer.x, layer.y, layer.width, layer.height), (20, 10, w, h));
        assert_eq!(layer.front[5], 5, "its pixels, the alpha byte dropped");
        assert_eq!(shared.gdi.surfaces[&top].pixels[10 * 1100 + 25], background, "the surface is not drawn on");
    }
    // The next frame takes the buffer the frame before last was in.
    let first = ctx.shared.borrow().gdi.layers[&top].front.as_ptr();
    let second: Vec<u32> = vec![0x00AB_CDEF; (w * h) as usize];
    present_layer(&ctx, &mut memory, dc, w, h, &second);
    let third: Vec<u32> = vec![0x0012_3456; (w * h) as usize];
    present_layer(&ctx, &mut memory, dc, w, h, &third);
    assert_eq!(ctx.shared.borrow().gdi.layers[&top].front.as_ptr(), first, "two buffers, taken in turn");
    // The screen as the desktop draws it: the layer over the surface,
    // inside the window.
    let mut screen = Surface::new(1200, 900, 32);
    {
        let shared = ctx.shared.borrow();
        let surface = &shared.gdi.surfaces[&top];
        shown_layer(&shared, top).unwrap().draw_on(&mut screen, 50, 60, surface.bounds());
    }
    assert_eq!(screen.pixels[(60 + 10) * 1200 + 50 + 20], 0x12_3456, "the layer's top left");
    assert_eq!(screen.pixels[(60 + 9) * 1200 + 50 + 20], 0, "above it, nothing");
    // A call reading the window's pixels (GetPixel on its DC) puts the
    // layer into the surface first.
    assert_eq!(dispatch(&ctx, &mut memory, &ImportName::ByName("GetPixel".into()), &[dc, 3, 4]).map(|o| o.value), Some(0x56_3412), "COLORREF of 0x123456");
    assert!(ctx.shared.borrow().gdi.layers.is_empty(), "flattened");
    assert_eq!(ctx.shared.borrow().gdi.surfaces[&top].pixels[14 * 1100 + 23], 0x12_3456);
}

#[test]
fn the_desktop_composes_a_layered_window_and_draws_the_layer_without_the_lock() {
    // The desktop drew VLC's 8 MB GL layer over the window's surface
    // with vlc.exe's lock held, 30 times a second: 214 ms of each 5 s
    // (#219). With the lock it now copies only the surface around the
    // layer, and keeps the layer's frame (shared, not copied) to draw
    // after it gives the lock back.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (top, _, dc) = gl_window(&ctx);
    let (w, h) = (1024, 768);
    present_layer(&ctx, &mut memory, dc, w, h, &vec![0x0011_2233; (w * h) as usize]).unwrap();
    ctx.shared.borrow_mut().gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0x00AA_AAAA);
    let mut screen = Surface::new(1200, 900, 32);
    screen.pixels.fill(0x0055_5555);
    let shot = compose_window(&ctx.shared.borrow(), top, &mut screen, 50, 60, true).expect("the layer, to draw later");
    assert_eq!(screen.pixels[60 * 1200 + 50], 0xAA_AAAA, "the surface around the layer");
    assert_eq!(screen.pixels[(60 + 10) * 1200 + 50 + 19], 0xAA_AAAA, "left of it");
    assert_eq!(screen.pixels[(60 + 10) * 1200 + 50 + 20], 0x55_5555, "under the layer the surface is not copied");
    assert_eq!(screen.pixels[(60 + 10 + 767) * 1200 + 50 + 20 + 1023], 0x55_5555);
    assert_eq!(screen.pixels[(60 + 10 + 768) * 1200 + 50 + 20], 0xAA_AAAA, "below it");
    // The program presents the next frames meanwhile: the shot keeps
    // its own, and the program another buffer.
    present_layer(&ctx, &mut memory, dc, w, h, &vec![0x0044_4444; (w * h) as usize]).unwrap();
    present_layer(&ctx, &mut memory, dc, w, h, &vec![0x0066_6666; (w * h) as usize]).unwrap();
    assert_eq!(ctx.shared.borrow().gdi.layers[&top].front[0], 0x66_6666);
    // Drawn with no lock, under a window in front of it.
    let front = Region::from_rect(Rect::new(100, 100, 200, 200));
    shot.draw_on(&mut screen, 50, 60, &front);
    assert_eq!(screen.pixels[(60 + 10) * 1200 + 50 + 20], 0x11_2233, "the frame it was taken with");
    assert_eq!(screen.pixels[150 * 1200 + 150], 0x55_5555, "not over the window in front");
    assert_eq!(screen.pixels[(60 + 10 + 767) * 1200 + 50 + 20 + 1023], 0x11_2233);
    // The same picture as the layer drawn over the whole surface.
    let mut whole = Surface::new(1200, 900, 32);
    whole.pixels.fill(0x0055_5555);
    compose_window(&ctx.shared.borrow(), top, &mut whole, 50, 60, false);
    let mut composed = Surface::new(1200, 900, 32);
    composed.pixels.fill(0x0055_5555);
    compose_window(&ctx.shared.borrow(), top, &mut composed, 50, 60, true).unwrap().draw_on(&mut composed, 50, 60, &Region::empty());
    assert_eq!(whole.pixels, composed.pixels);
    assert_eq!(whole.pixels[(60 + 10) * 1200 + 50 + 20], 0x66_6666, "with_layer false: drawn there and then");
}

/// #870: what a window shows at a point is its layer's pixel where a
/// layer shows (VLC's video is a GL layer over its window's surface,
/// which has nothing of it), else its surface's: Alt+Tab's picture of
/// the window is made of that.
#[test]
fn what_a_window_shows_at_a_point_is_its_layers_where_one_shows() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (top, _, dc) = gl_window(&ctx);
    ctx.shared.borrow_mut().gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0xFF12_3456);
    let at = |x: i32, y: i32| {
        let shared = ctx.shared.borrow();
        shoot_window(&shared, top).unwrap().pixel(x, y, shared.gdi.surfaces[&top].pixels[(y * 1100 + x) as usize])
    };
    // No layer: the surface's, its top byte dropped.
    assert_eq!(at(30, 20), 0x12_3456);
    // A frame 1024 by 768 at (20, 10): its pixels there, the
    // surface's around it.
    let (w, h) = (1024, 768);
    let frame: Vec<u32> = (0..w * h).map(|i| 0xFF00_0000 | i as u32).collect();
    present_layer(&ctx, &mut memory, dc, w, h, &frame).unwrap();
    assert_eq!(at(20, 10), 0);
    assert_eq!(at(25, 12), (2 * w + 5) as u32);
    assert_eq!(at(20 + w - 1, 10 + h - 1), (w * h - 1) as u32);
    assert_eq!((at(19, 10), at(20, 9), at(20 + w, 10), at(20, 10 + h)), (0x12_3456, 0x12_3456, 0x12_3456, 0x12_3456));
    // A layer that is not opaque is over the surface: half of each.
    let shot = LayerShot { pixels: std::sync::Arc::new(vec![0x8080_0000; 4]), x: 0, y: 0, width: 2, height: 2, region: Region::from_rect(Rect::new(0, 0, 2, 1)), alpha: true, translucent: true, changes: Default::default() };
    assert_eq!(shot.over(1, 0, 0x0000_00FF), 0x80_007F);
    assert_eq!(shot.over(1, 1, 0xFF00_00FF), 0x00_00FF, "outside where it shows");
}

/// #919: a read from the screen DC (GetDC(0), CreateDC("DISPLAY"))
/// gives the screen as shown: BitBlt, StretchBlt and GetPixel read a
/// window's pixels where it is on the screen and the desktop around
/// it, and what the window draws later is read by the next call.
#[test]
fn a_blit_from_the_screen_dc_reads_the_windows_as_shown() {
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    let top = 0x1_0010;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (320, 200);
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: top, x: 30, y: 40, width: 100, height: 50, style: 0x8000_0000, visible: true, ..Default::default() });
        crate::win32::user::ensure_surface(&mut shared, top);
        let surface = shared.gdi.surfaces.get_mut(&top).unwrap();
        surface.pixels.fill(0x0012_3456);
        surface.pixels[0] = 0x00FF_0000;
    }
    let screen = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Screen);
    let pixel = |memory: &mut Reads, dc: u32, x: i32, y: i32| gdi(&ctx, memory, "GetPixel", &[dc, x as u32, y as u32]);
    // (GetPixel gives COLORREF: 0x00BBGGRR.)
    assert_eq!(pixel(&mut memory, screen, 30, 40), 0x0000_00FF, "the window's top left");
    assert_eq!(pixel(&mut memory, screen, 129, 89), 0x0056_3412, "its bottom right");
    assert_eq!(pixel(&mut memory, screen, 29, 40), 0x0080_8000, "the desktop left of it");
    assert_eq!(pixel(&mut memory, screen, 130, 90), 0x0080_8000);
    assert_eq!(pixel(&mut memory, screen, 319, 199), 0x0080_8000, "the screen's last pixel");
    assert_eq!(pixel(&mut memory, screen, 320, 199), u32::MAX, "outside the screen");

    // A screenshot: the whole screen into a bitmap.
    let target = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[screen, 320, 200]);
    gdi(&ctx, &mut memory, "SelectObject", &[target, bitmap]);
    assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[target, 0, 0, 320, 200, screen, 0, 0, 0x00CC_0020]), 1);
    assert_eq!(pixel(&mut memory, target, 30, 40), 0x0000_00FF);
    assert_eq!(pixel(&mut memory, target, 31, 40), 0x0056_3412);
    assert_eq!(pixel(&mut memory, target, 29, 39), 0x0080_8000);
    assert_eq!(pixel(&mut memory, target, 130, 40), 0x0080_8000);

    // The window draws, and moves: the next read shows it.
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0x0000_FF00);
        shared.gui.window_mut(top).unwrap().x = 200;
    }
    // A part of the screen, to twice its size (a magnifier).
    assert_eq!(gdi(&ctx, &mut memory, "StretchBlt", &[target, 0, 0, 20, 20, screen, 195, 40, 10, 10, 0x00CC_0020]), 1);
    assert_eq!(pixel(&mut memory, target, 9, 0), 0x0080_8000, "screen (199, 40): the desktop");
    assert_eq!(pixel(&mut memory, target, 10, 0), 0x0000_FF00, "screen (200, 40): the window");
    assert_eq!(pixel(&mut memory, target, 19, 19), 0x0000_FF00);
    assert_eq!(pixel(&mut memory, target, 30, 40), 0x0000_00FF, "the rest of the bitmap as it was");
}

/// #919: where a desktop composes the screen (bare metal), the screen
/// DC reads what it shows: every program's windows, not only this
/// one's.
#[test]
fn the_screen_dc_reads_what_the_host_shows() {
    fn shown(surface: &mut Surface, rows: core::ops::Range<i32>) {
        if surface.width != 64 {
            *surface = Surface::new(64, 48, 24);
        }
        for y in rows.start.max(0)..rows.end.min(48) {
            surface.pixels[y as usize * 64..][..64].fill(0x00AB_CDEF);
        }
        if rows.contains(&47) {
            surface.pixels[47 * 64 + 63] = 0x0001_0203;
        }
    }
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
    ctx.shared.borrow_mut().gdi.shown = Some(shown);
    let screen = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Screen);
    let target = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[screen, 64, 48]);
    gdi(&ctx, &mut memory, "SelectObject", &[target, bitmap]);
    assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[target, 0, 0, 64, 48, screen, 0, 0, 0x00CC_0020]), 1);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[target, 0, 0]), 0x00EF_CDAB);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[target, 63, 47]), 0x0003_0201);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[screen, 63, 47]), 0x0003_0201);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[screen, 64, 47]), u32::MAX, "outside the screen");
    // GetPixel asks the host for the row it reads only.
    let screen = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Screen);
    ctx.shared.borrow_mut().gdi.screen.pixels.fill(0);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[screen, 5, 7]), 0x00EF_CDAB);
    let shared = ctx.shared.borrow();
    let surface = &shared.gdi.screen;
    assert_eq!((surface.pixels[6 * 64 + 5], surface.pixels[7 * 64 + 5], surface.pixels[8 * 64 + 5]), (0, 0x00AB_CDEF, 0));
}

#[test]
fn a_window_without_a_layer_is_copied_whole_and_clipped_to_the_screen() {
    let ctx = ApiContext::default();
    let (top, _, _) = gl_window(&ctx);
    ctx.shared.borrow_mut().gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0x0012_3456);
    let mut screen = Surface::new(1000, 700, 32);
    assert!(compose_window(&ctx.shared.borrow(), top, &mut screen, -10, 5, true).is_none());
    assert_eq!(screen.pixels[5 * 1000], 0x12_3456);
    assert_eq!(screen.pixels[4 * 1000], 0, "above the window");
    assert_eq!(screen.pixels[699 * 1000 + 999], 0x12_3456, "to the screen's edge");
    assert!(compose_window(&ctx.shared.borrow(), 0x9999, &mut screen, 0, 0, true).is_none(), "no surface: nothing");
}

/// #563: a program whose lock the desktop could not have keeps the
/// copies of its windows through the frame's sweep; another's that
/// were not updated go.
#[test]
fn the_copies_of_a_busy_program_are_kept_through_a_sweep() {
    let mut copies = SurfaceCopies::default();
    let surface = Surface::new(8, 8, 24);
    let all = Region::from_rect(surface.bounds());
    let parts = drawn_parts::DrawnParts::default();
    assert_eq!(copies.update(1, 0x10, &parts, 1, 0, &surface, &all), Changed::All);
    assert_eq!(copies.update(2, 0x20, &parts, 1, 0, &surface, &all), Changed::All);
    copies.sweep();
    // The next frame: program 1 busy (kept), program 2 gone.
    copies.keep(1);
    copies.sweep();
    assert!(copies.get(1, 0x10).is_some(), "kept as it was");
    assert!(copies.get(2, 0x20).is_none(), "not drawn: forgotten");
    copies.sweep();
    assert!(copies.get(1, 0x10).is_none(), "kept for one sweep only");
}

#[test]
fn the_desktop_copies_a_window_surface_again_only_once_it_changed() {
    // #277: the desktop copied VLC's window surface into every frame
    // with vlc.exe's lock held, though only the video's layer over it
    // changed. It now keeps a copy of what the frame shows of it,
    // made again only once the program drew on its windows, and
    // composes from it without the lock.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (top, child, gl_dc) = gl_window(&ctx);
    let top_dc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Window { hwnd: top, client: true, paint: None });
    let (w, h) = (1024, 768);
    let mut copies = SurfaceCopies::default();
    let update_with = |copies: &mut SurfaceCopies, now: u64, with_layer: bool| {
        let shared = ctx.shared.borrow();
        let surface = &shared.gdi.surfaces[&top];
        let reads = shoot_window(&shared, top).unwrap().reads(surface.bounds(), with_layer);
        copies.update(7, top, &shared.gdi.drawn_parts, shared.gui.drawn(), now, surface, &reads).any()
    };
    let update = |copies: &mut SurfaceCopies, now: u64| update_with(copies, now, true);
    assert!(update(&mut copies, 0), "the first frame copies it");
    assert!(!update(&mut copies, 1_000), "unchanged: kept");
    assert_eq!(copies.take_counts(), (1, 1));
    let background = sys_color(15);
    assert_eq!(copies.get(7, top).unwrap().pixels[15 * 1100 + 25], background, "no layer yet: all of it");
    // GL frames and another process's frames are layers: the desktop
    // draws again, the surface is not copied again.
    let drawn = ctx.shared.borrow().gui.drawn();
    ctx.shared.borrow().gui.take_dirty();
    present_layer(&ctx, &mut memory, gl_dc, w, h, &vec![0x0011_2233; (w * h) as usize]).unwrap();
    assert!(ctx.shared.borrow().gui.take_dirty(), "a new frame to show");
    {
        let mut shared = ctx.shared.borrow_mut();
        show_hosted(&mut shared, top, child, 0x9_0000, 0, 0, Region::from_rect(Rect::new(0, 0, 2, 2)), 2, 2, &[0x00FF_0000; 4], false);
        assert!(shared.gui.take_dirty());
        assert_eq!(shared.gui.drawn(), drawn, "the surface did not change");
        // (Back to the GL frame for the rest.)
        shared.gdi.layers.clear();
    }
    present_layer(&ctx, &mut memory, gl_dc, w, h, &vec![0x0011_2233; (w * h) as usize]).unwrap();
    assert!(!update(&mut copies, 2_000));
    // Drawing on the window: copied again, with what was drawn, but
    // not under the layer, which the frame does not show.
    ctx.shared.borrow_mut().gdi.surfaces.get_mut(&top).unwrap().pixels[15 * 1100 + 25] = 0x00AB_CDEF;
    assert_eq!(dispatch(&ctx, &mut memory, &ImportName::ByName("PatBlt".into()), &[top_dc, 0, 0, 4, 4, 0x0000_0042]).map(|o| o.value), Some(1), "BLACKNESS");
    assert_ne!(ctx.shared.borrow().gui.drawn(), drawn);
    assert_eq!(copies.get(7, top).unwrap().pixels[0], background, "the copy as it was");
    assert!(update(&mut copies, 3_000));
    assert_eq!(copies.get(7, top).unwrap().pixels[0], 0, "drawn");
    assert_eq!(copies.get(7, top).unwrap().pixels[15 * 1100 + 25], background, "under the layer: not copied");
    // A window washed out as not responding shows its surface under
    // the layer: that part is copied then, the program's count the same.
    assert!(update_with(&mut copies, 3_000, false));
    assert_eq!(copies.get(7, top).unwrap().pixels[15 * 1100 + 25], 0xAB_CDEF);
    assert!(!update_with(&mut copies, 3_000, false));
    assert!(!update(&mut copies, 3_000), "less than the copy has");
    // Composed from the copy without the lock: as with the lock.
    let mut with_lock = Surface::new(1200, 900, 32);
    let mut from_copy = Surface::new(1200, 900, 32);
    let layer = compose_window(&ctx.shared.borrow(), top, &mut with_lock, 50, 60, true).unwrap();
    layer.draw_on(&mut with_lock, 50, 60, &Region::empty());
    let shot = shoot_window(&ctx.shared.borrow(), top).unwrap();
    assert!(!shot.shows_behind());
    let layer = shot.compose(copies.get(7, top).unwrap(), &mut from_copy, 50, 60, true).expect("its layer, to draw later");
    layer.draw_on(&mut from_copy, 50, 60, &Region::empty());
    assert!(with_lock.pixels == from_copy.pixels);
    assert_eq!(from_copy.pixels[60 * 1200 + 50], 0, "the surface's pixels");
    assert_eq!(from_copy.pixels[(60 + 10) * 1200 + 50 + 20], 0x11_2233, "the layer's");
    // Reading the GL window's pixels puts the layer into the surface:
    // that is drawing on it.
    let drawn = ctx.shared.borrow().gui.drawn();
    dispatch(&ctx, &mut memory, &ImportName::ByName("GetPixel".into()), &[gl_dc, 0, 0]);
    assert!(ctx.shared.borrow().gdi.layers.is_empty());
    assert_ne!(ctx.shared.borrow().gui.drawn(), drawn);
    assert!(update(&mut copies, 4_000));
    // A copy is made again after a second whatever the program says,
    // and for a surface of another size or format.
    assert!(!update(&mut copies, 4_000 + SURFACE_COPY_US - 1));
    assert!(update(&mut copies, 4_000 + SURFACE_COPY_US));
    let drawn = ctx.shared.borrow().gui.drawn();
    let all = Region::from_rect(Rect::new(0, 0, 10, 10));
    let mut small = Surface::new(10, 10, 24);
    small.pixels.fill(0x0012_3456);
    let parts = drawn_parts::DrawnParts::default();
    assert_eq!(copies.update(7, top, &parts, drawn, 4_000 + SURFACE_COPY_US, &small, &all), Changed::All);
    assert_eq!((copies.get(7, top).unwrap().width, copies.get(7, top).unwrap().pixels[99]), (10, 0x12_3456));
    assert_eq!(copies.update(7, top, &parts, drawn, 4_000 + SURFACE_COPY_US, &Surface::with_alpha(10, 10), &all), Changed::All);
    assert!(copies.get(7, top).unwrap().alpha);
    // A window not composed in a frame (gone, hidden) is forgotten.
    copies.sweep();
    assert!(copies.get(7, top).is_some());
    copies.sweep();
    assert!(copies.get(7, top).is_none());
}

#[test]
fn a_shaped_window_with_a_gl_layer_shows_the_desktop_outside_its_region() {
    // SetWindowRgn (#259): the surface copied under the lock and the
    // layer drawn after it both stop at the window region.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (top, _, dc) = gl_window(&ctx);
    let (w, h) = (1024, 768);
    present_layer(&ctx, &mut memory, dc, w, h, &vec![0x0011_2233; (w * h) as usize]).unwrap();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0x00AA_AAAA);
        // A region over the surface's top left and part of the layer.
        let shape = Region::from_rect(Rect::new(0, 0, 500, 400));
        shared.gui.window_mut(top).unwrap().region = Some(shape);
    }
    let desktop = 0x0055_5555;
    for with_layer in [true, false] {
        let mut screen = Surface::new(1200, 900, 32);
        screen.pixels.fill(desktop);
        if let Some(shot) = compose_window(&ctx.shared.borrow(), top, &mut screen, 50, 60, with_layer) {
            shot.draw_on(&mut screen, 50, 60, &Region::empty());
        }
        let at = |x: i32, y: i32| screen.pixels[((60 + y) * 1200 + 50 + x) as usize];
        assert_eq!(at(0, 0), 0xAA_AAAA, "the surface inside the region");
        assert_eq!(at(20, 10), 0x11_2233, "the layer inside the region");
        assert_eq!(at(499, 399), 0x11_2233);
        assert_eq!(at(500, 10), desktop, "the layer stops at the region ({with_layer})");
        assert_eq!(at(20, 400), desktop, "below it too");
        assert_eq!(at(1099, 0), desktop, "the surface stops at it");
        assert_eq!(at(0, 799), desktop);
    }
}

#[test]
fn a_small_gl_frame_is_drawn_into_the_surface_and_a_gone_windows_layer_goes() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let (top, child, dc) = gl_window(&ctx);
    assert_eq!(present_layer(&ctx, &mut memory, dc, 640, 480, &vec![0; 640 * 480]), None, "for draw_frame");
    present_layer(&ctx, &mut memory, dc, 1024, 768, &vec![0; 1024 * 768]).unwrap();
    // Hidden: not shown; destroyed: gone.
    ctx.shared.borrow_mut().gui.window_mut(child).unwrap().visible = false;
    assert!(shown_layer(&ctx.shared.borrow(), top).is_none());
    crate::win32::user::testing_destroy_window_record(&ctx, child);
    assert!(ctx.shared.borrow().gdi.layers.is_empty());
}
