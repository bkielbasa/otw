//! `SetWindowThemeAttribute`'s answers against Windows' (nana2588.cpp
//! `theme`, run 52408905041) and what the caption then shows, in a 64-bit
//! and a 32-bit process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::gfx::Rgb;
use crate::win32::icon::{Icon, IconImage};
use crate::win32::user::{paint_nc, CAPTION_HEIGHT, WS_CAPTION, WS_SYSMENU, WS_VISIBLE};
use crate::win32::{GuestClass, GuestWindow};

const HWND: u32 = 0x20;
const ICON: u32 = 0x50_0001;
const RED: Rgb = 0x12_34_56;
const DATA: u64 = 0x3000;

fn attribute(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, kind: u32, options: [u32; 2], size: u32) -> u32 {
    memory.write_u32_at(DATA, options[0]).unwrap();
    memory.write_u32_at(DATA + 4, options[1]).unwrap();
    let name = ImportName::ByName("SetWindowThemeAttribute".into());
    assert_eq!(SystemCalls::arg_count(ctx, "UxTheme.dll", &name), Some(4));
    let args = [hwnd, kind, DATA as u32, size];
    let args = if ctx.shared.borrow().x64 { Args::new(args.map(u64::from).to_vec(), true) } else { Args::narrow(&args) };
    SystemCalls::call(ctx, memory, "UxTheme.dll", &name, &args, 0).expect("an answer").value
}

fn processes() -> [(ApiContext, Sparse); 2] {
    [x64(), x86()].map(|(ctx, memory)| {
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.classes.push(GuestClass { name: "Main".into(), icon: ICON, ..Default::default() });
            let style = WS_CAPTION | WS_SYSMENU | WS_VISIBLE;
            shared.gui.windows.push(GuestWindow { hwnd: HWND, class: "Main".into(), title: "Okno".into(), style, visible: true, width: 300, height: 100, ..Default::default() });
            let image = IconImage { width: 16, height: 16, pixels: vec![Some(RED); 256] };
            shared.gui.icons.insert(ICON, Icon { large: image.clone(), small: image });
        }
        (ctx, memory)
    })
}

#[test]
fn only_a_windows_options_are_taken() {
    for (ctx, mut memory) in processes() {
        for size in [0, 4, 7, 12] {
            assert_eq!(attribute(&ctx, &mut memory, HWND, 1, [3, 3], size), 0x8007_0057, "size {size}");
        }
        for kind in [0, 2] {
            assert_eq!(attribute(&ctx, &mut memory, HWND, kind, [3, 3], 8), 0x8007_0057, "kind {kind}");
        }
        for hwnd in [0, 0x7777] {
            assert_eq!(attribute(&ctx, &mut memory, hwnd, 1, [3, 3], 8), 0x8000_4005, "no window");
        }
        assert_eq!(caption_shows(&ctx.shared.borrow(), HWND), (true, true), "refused: nothing changed");
        assert_eq!(attribute(&ctx, &mut memory, user::DESKTOP_HWND, 1, [3, 3], 8), 0, "the desktop");
        for options in [[0x100, 0x100], [0x100, 0], [3, 0]] {
            assert_eq!(attribute(&ctx, &mut memory, HWND, 1, options, 8), 0, "{options:x?}");
        }
        assert_eq!(caption_shows(&ctx.shared.borrow(), HWND), (true, true), "none in the mask");
    }
}

#[test]
fn the_caption_leaves_out_what_they_say() {
    for (ctx, mut memory) in processes() {
        // How many of the caption's pixels are the icon's, and how many
        // different ones there are where the title goes.
        let shown = || {
            paint_nc(&mut ctx.shared.borrow_mut(), HWND);
            let shared = ctx.shared.borrow();
            let surface = shared.gdi.surfaces.get(&HWND).unwrap();
            let area = |from: i32, to: i32| (6..CAPTION_HEIGHT).flat_map(move |y| (from..to).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap_or(0) & 0xFF_FFFF);
            let icon = area(0, 40).filter(|&pixel| pixel == RED).count() > 0;
            let title: std::collections::BTreeSet<u32> = area(45, 80).collect();
            (title.len() > 1, icon)
        };
        assert_eq!(shown(), (true, true));
        ctx.shared.borrow_mut().gui.window_mut(HWND).unwrap().nc_dirty = false;
        assert_eq!(attribute(&ctx, &mut memory, HWND, 1, [1, 3], 8), 0);
        assert!(ctx.shared.borrow().gui.window(HWND).unwrap().nc_dirty, "drawn again");
        assert_eq!(shown(), (false, true));
        // (Only the mask's bits change.)
        assert_eq!(attribute(&ctx, &mut memory, HWND, 1, [2, 2], 8), 0);
        assert_eq!(shown(), (false, false));
        assert_eq!(attribute(&ctx, &mut memory, HWND, 1, [0, 1], 8), 0);
        assert_eq!(shown(), (true, false));
    }
}
