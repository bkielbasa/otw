//! #2345: the two toolbars of the Explorer-style file dialog, given the
//! buttons the dialog gives them (`filedlg_bars.rs`), are laid out as
//! Windows' are (`scripts/windows-oracle/filedlg2345.c`, run 51916240820,
//! round b1; `testdata/filedlg2345-windows.txt`):
//!
//! ```text
//! places: 5 buttons, button size 87x52, ... rows 5
//!   button 0: command 41060 state 24 style 20 ... at 0,0 87x52 text="Home"
//!   button 4: command 41064 state 04 style 20 ... at 0,208 87x52 text="Network"
//! toolbar: 4 buttons, button size 23x22, ... extended style 00000001, rows 1
//!   button 0: command 40971 state 00 style 00 ... at 0,0 23x22
//!   button 3: command 40970 state 04 style 80 ... at 69,0 32x22
//! ```

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use crate::win32::commctrl::{button_size, toolbar_proc, TBBUTTON};
    use crate::win32::filedlg::bars::{BACK, NEW_FOLDER, PLACES, PLACES_RECT, PLACE_FIRST, TOOLBAR_RECT, UP, VIEWS};
    use crate::win32::gfx::Rect;
    use crate::win32::{unicode, ApiContext, GuestMemory};

    type Memory = crate::win32::nt6::testing::Sparse;

    const CCS_NORESIZE: u32 = 0x4;
    const CCS_NODIVIDER: u32 = 0x40;

    fn labelled_toolbar(ptr: u32, style: u32) -> (ApiContext, Memory, u32) {
        let ctx = ApiContext::default();
        let memory = Memory::new(ptr);
        let hwnd = 0x700;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            class: "ToolbarWindow32".into(),
            style: style | CCS_NORESIZE | CCS_NODIVIDER,
            width: 600,
            height: 40,
            visible: true,
            ..Default::default()
        });
        (ctx, memory, hwnd)
    }

    fn item_rect(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, index: u32) -> Rect {
        assert_eq!(toolbar_proc(ctx, memory, hwnd, 0x41D, index, 0x2_8000), 1, "TB_GETITEMRECT {index}");
        Rect::new(
            memory.read_u32(0x2_8000).unwrap() as i32,
            memory.read_u32(0x2_8004).unwrap() as i32,
            memory.read_u32(0x2_8008).unwrap() as i32,
            memory.read_u32(0x2_800C).unwrap() as i32,
        )
    }

    fn size_of_buttons(ctx: &ApiContext, memory: &mut Memory, hwnd: u32) -> (i32, i32) {
        let size = toolbar_proc(ctx, memory, hwnd, 0x43A, 0, 0);
        ((size & 0xFFFF) as i32, (size >> 16) as i32)
    }

    /// A toolbar of `style` and `size` given `buttons` (image, command,
    /// state, style, name) after `setup` messages, as the dialog makes it.
    fn bar(ptr: u32, style: u32, size: (i32, i32), setup: &[(u32, u32)], buttons: &[(u32, u32, u8, u8, &str)]) -> (ApiContext, Memory, u32) {
        let (ctx, mut memory, hwnd) = labelled_toolbar(ptr, style);
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            (w.width, w.height) = size;
        }
        for &(msg, lparam) in setup {
            toolbar_proc(&ctx, &mut memory, hwnd, msg, 0, lparam);
        }
        let each = button_size(&memory);
        for (n, (image, command, state, style, name)) in buttons.iter().enumerate() {
            let text_at = 0x3_0000 + n as u32 * 0x100;
            unicode::write_wide(&mut memory, text_at, &name.encode_utf16().collect::<Vec<u16>>(), true);
            let string = if name.is_empty() { u32::MAX } else { text_at };
            crate::win32::x64::write_struct(&mut memory, &TBBUTTON, 0x2_2000 + n as u32 * each, &[*image, *command, u32::from(*state), u32::from(*style), 0, 0, string]);
        }
        toolbar_proc(&ctx, &mut memory, hwnd, 0x41E, each, 0);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x444, buttons.len() as u32, 0x2_2000), 1, "TB_ADDBUTTONSW");
        (ctx, memory, hwnd)
    }

    /// The bar of places: five buttons of 87 x 52 one under the other, five
    /// rows, for 32- and 64-bit programs.
    #[test]
    fn the_bar_of_places_has_five_rows_of_87_by_52() {
        for ptr in [4, 8] {
            let buttons: Vec<(u32, u32, u8, u8, &str)> = PLACES.iter().enumerate().map(|(i, name)| (i as u32, PLACE_FIRST + i as u32, if i < 4 { 0x24 } else { 0x04 }, 0x20, *name)).collect();
            // TBSTYLE_TRANSPARENT | CUSTOMERASE | FLAT | WRAPABLE | TOOLTIPS.
            let (ctx, mut memory, hwnd) = bar(ptr, 0xAB00, (PLACES_RECT.2, PLACES_RECT.3), &[(0x454, 0x80), (0x420, 32 | 32 << 16)], &buttons);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x41F, 0, 87 | 52 << 16);
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x418, 0, 0), 5, "ptr {ptr}: TB_BUTTONCOUNT");
            assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (87, 52), "ptr {ptr}");
            for index in 0..5 {
                assert_eq!(item_rect(&ctx, &mut memory, hwnd, index), Rect::sized(0, 52 * index as i32, 87, 52), "ptr {ptr}: button {index}");
            }
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x428, 0, 0), 5, "ptr {ptr}: TB_GETROWS");
            // TB_GETSTATE: as given; TB_COMMANDTOINDEX of the last.
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x412, PLACE_FIRST, 0), 0x24, "ptr {ptr}");
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x412, PLACE_FIRST + 4, 0), 0x04, "ptr {ptr}");
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x419, PLACE_FIRST + 4, 0), 4, "ptr {ptr}");
        }
    }

    /// The toolbar right of Look in: back (greyed), up, new folder, each
    /// 23 x 22, and the views, a whole drop-down 32 wide.
    #[test]
    fn the_toolbar_has_three_buttons_and_a_drop_down() {
        for ptr in [4, 8] {
            let buttons = [(0, BACK, 0, 0, ""), (1, UP, 4, 0, ""), (2, NEW_FOLDER, 4, 0, ""), (3, VIEWS, 4, 0x80, "")];
            // TBSTYLE_TRANSPARENT | FLAT | TOOLTIPS.
            let (ctx, mut memory, hwnd) = bar(ptr, 0x8900, (TOOLBAR_RECT.2, TOOLBAR_RECT.3), &[(0x454, 0x01), (0x420, 16 | 16 << 16)], &buttons);
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x418, 0, 0), 4, "ptr {ptr}: TB_BUTTONCOUNT");
            assert_eq!(size_of_buttons(&ctx, &mut memory, hwnd), (23, 22), "ptr {ptr}");
            let rects: Vec<Rect> = (0..4).map(|index| item_rect(&ctx, &mut memory, hwnd, index)).collect();
            assert_eq!(rects, [Rect::sized(0, 0, 23, 22), Rect::sized(23, 0, 23, 22), Rect::sized(46, 0, 23, 22), Rect::sized(69, 0, 32, 22)], "ptr {ptr}");
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x428, 0, 0), 1, "ptr {ptr}: TB_GETROWS");
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x412, BACK, 0), 0, "ptr {ptr}: back is greyed");
            // TB_SETSTATE, as the dialog enables it once a folder was left.
            toolbar_proc(&ctx, &mut memory, hwnd, 0x411, BACK, 4);
            assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x412, BACK, 0), 4, "ptr {ptr}");
        }
    }
}
