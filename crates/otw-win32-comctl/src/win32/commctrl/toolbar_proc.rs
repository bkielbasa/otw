//! A toolbar's hit testing, hot button, bitmaps and window procedure.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// TB_HITTEST's answer for (`x`, `y`) with the buttons' rectangles
/// and whether each is a separator and hidden: the index of the button
/// the point is in (a disabled one too); for a separator, the negative
/// of one more than its index; off the buttons, the negative of two more
/// than the index of the last button of the row the point is beside (of
/// the last row, below them all: one more than the count); above the
/// first row, the count.
///
/// Windows Server 2022 and 2025, comctl32 version 5
/// (`scripts/windows-oracle/tabs917.c`, run 50482346371, kept as
/// `testdata/tabs917-windows.txt`): two buttons 23 wide, "-3:-3 0:0
/// 23:1 46:-3" along their row and "-3:-3" below it; a button, a
/// separator, two buttons "-3:-5 0:0 23:-2 31:2 54:3 77:-5"; two rows of
/// two "-3:-3 0:0 23:1 46:-3" and "-3:-5 0:2 23:3 46:-5"; no buttons
/// -1. A TBSTYLE_FLAT toolbar (`flat`) answers the count in the row of
/// pixels just under its first row of buttons too (#971: buttons
/// `0,0..23,22`, "-3:2" at y 22 and "-3:-3" at y 23; only one row of
/// flat buttons was measured).
pub(super) fn hit_test(rects: &[Rect], kinds: &[(bool, bool)], flat: bool, x: i32, y: i32) -> i32 {
    let shown = |i: usize| !kinds[i].1 && !rects[i].is_empty();
    if let Some(i) = (0..rects.len()).find(|&i| shown(i) && rects[i].contains(x, y)) {
        return if kinds[i].0 { -(i as i32) - 1 } else { i as i32 };
    }
    let count = rects.len() as i32;
    let Some(first) = (0..rects.len()).find(|&i| shown(i)) else { return -count - 1 };
    if y < rects[first].top || (flat && y == rects[first].bottom) {
        return count;
    }
    // The rows: each starts with the first button shown at a new top.
    let mut top = rects[first].top;
    for i in (first + 1..rects.len()).filter(|&i| shown(i)) {
        if rects[i].top != top {
            // `i` starts a row: was the point beside the one before it?
            if y < rects[i].top {
                return -(i as i32) - 1;
            }
            top = rects[i].top;
        }
    }
    -count - 1
}

/// The button at (`x`, `y`) of the toolbar's client area that can be hot:
/// not a separator, not hidden (Wine's TOOLBAR_InternalHitTest).
fn button_at(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> Option<usize> {
    let rects = rects(ctx, hwnd);
    with_toolbar(ctx, hwnd, |t| {
        t.buttons.iter().zip(&rects).position(|(b, r)| !r.is_empty() && r.contains(x, y) && b.state & TBSTATE_HIDDEN == 0).filter(|&i| t.buttons[i].style & BTNS_SEP == 0)
    })
}

/// Make button `new` hot (None: none), as Wine's TOOLBAR_SetHotItemEx:
/// the parent is told first (TBN_HOTITEMCHANGE with NMTBHOTITEM: the old
/// and new commands, `reason` with HICF_ENTERING when none was hot,
/// HICF_LEAVING when none will be) and may refuse (a non-zero answer); a
/// disabled button is never hot. The two buttons are drawn again.
fn set_hot(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, new: Option<usize>, reason: u32) {
    let (old, old_id, new_id, enabled) = with_toolbar(ctx, hwnd, |t| {
        let command = |i: Option<usize>| i.and_then(|i| t.buttons.get(i)).map_or(0, |b| b.command);
        (t.hot, command(t.hot), command(new), new.and_then(|i| t.buttons.get(i)).is_some_and(|b| b.state & TBSTATE_ENABLED != 0))
    });
    if old == new {
        return;
    }
    let mut flags = reason;
    if old.is_none() {
        flags |= HICF_ENTERING;
    }
    if new.is_none() {
        flags |= HICF_LEAVING;
    }
    let (parent, id) = notify_parent(ctx, hwnd);
    let refused = parent != 0 && {
        let block = user::scratch(ctx, 48);
        let _ = memory.write_bytes(block, &[0u8; 48]);
        let view = crate::win32::x64::View::new(memory, &NMTBHOTITEM, block);
        for (field, value) in [(0, hwnd), (1, id), (2, TBN_HOTITEMCHANGE), (4, old_id), (5, new_id), (6, flags)] {
            view.set(memory, field, value);
        }
        let answer = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
        user::free_scratch(ctx, block);
        answer != 0
    };
    if refused {
        return;
    }
    with_toolbar(ctx, hwnd, |t| t.hot = new.filter(|_| enabled));
    invalidate(ctx, hwnd);
}

/// The pointer moved over the toolbar (Wine's TOOLBAR_MouseMove): the
/// button under it is hot in a flat or themed toolbar (with anchor
/// highlighting only another button, not none), and the toolbar watches
/// for the pointer leaving (TrackMouseEvent TME_LEAVE) to make none hot.
fn mouse_moved(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, lparam: u32) {
    let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
    if ctx.shared.borrow().gui.mouse_leave != hwnd {
        // TRACKMOUSEEVENT { cbSize, TME_LEAVE, hwndTrack, 0 }.
        let block = user::scratch(ctx, 32);
        let _ = memory.write_bytes(block, &[0u8; 32]);
        let size = if memory.ptr_size() == 8 { 24 } else { 16 };
        let _ = memory.write_u32(block, size);
        let _ = memory.write_u32(block + 4, 2);
        let _ = memory.write_u32(block + 8, hwnd);
        user::track_mouse_event(ctx, memory, u64::from(block));
        user::free_scratch(ctx, block);
    }
    if !tracks_hot(ctx, hwnd) {
        return;
    }
    let hit = button_at(ctx, hwnd, x, y);
    if !with_toolbar(ctx, hwnd, |t| t.anchor) || hit.is_some() {
        set_hot(ctx, memory, hwnd, hit, HICF_MOUSE);
    }
}

fn add_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, count: u32, info: u64) -> u32 {
    // TBADDBITMAP: hInst, nID (both pointer-sized), at its whole address
    // (a 64-bit program's may be above 4 GiB, #2028).
    let size = u64::from(memory.ptr_size());
    let instance = memory.read_ptr_at(info).unwrap_or(0);
    let instance = if instance == u64::MAX { u32::MAX } else { instance as u32 };
    let id = memory.read_ptr_at(info + size).unwrap_or(0) as u32;
    // HINST_COMMCTRL's standard images make the images 16 x 16 (the
    // small ones: IDB_STD_SMALL_COLOR, IDB_VIEW_SMALL_COLOR,
    // IDB_HIST_SMALL_COLOR, 2) or 24 x 24 (the large ones, each a small
    // one's number and 1) as TB_SETBITMAPSIZE does, whatever size it or
    // an image list gave before, and whatever the toolbar's list holds
    // already: the list keeps its size and takes the strip cut at its
    // own width. Windows Server 2022 and 2025, comctl32 versions 5 and
    // 6 (#1040, tb1040.c, run 50547136013; #1086, tb1086.c, run
    // 50801590477): after TB_SETBITMAPSIZE 20 x 10, 8 x 8 or 32 x 32 the
    // small ones make buttons 23 x 22, a TBSTYLE_LIST toolbar's 47, 35
    // and 59 x 22, and the list 16 x 16; the large ones 31 x 30 (51 and
    // 67 x 30 after 16 and 32) and the list 24 x 24. The large standard
    // ones after the small leave a list of 16 x 16 with 37 images (15,
    // and 360 pixels of 16), the small after the large one of 24 x 24
    // with 25.
    let standard = (instance == u32::MAX && matches!(id, 0..=5 | 8 | 9)).then(|| (if id & 1 == 0 { 16 } else { 24 }, [15, 12, 5][id as usize / 4]));
    if let Some((side, _)) = standard {
        set_bitmap_size(ctx, memory, hwnd, (side, side));
    }
    let (bw, bh) = with_toolbar(ctx, hwnd, |t| t.bitmap_size);
    let list = with_toolbar(ctx, hwnd, |t| if t.image_list != 0 { t.image_list } else { t.own_list });
    let list = if list != 0 {
        list
    } else {
        let list = new_image_list(ctx, memory, bw, bh);
        with_toolbar(ctx, hwnd, |t| t.own_list = list);
        list
    };
    let (first, bw, bh) = ctx.shared.borrow().ext.get::<ImageLists>().get(&list).map(|l| (l.images.len() as u32, l.width, l.height)).unwrap_or((0, bw, bh));
    let count = match standard {
        Some((side, images)) if side != bw && bw > 0 => (images * side / bw) as u32,
        _ => count,
    };
    if list == 0 || !images_fit(bw, bh, first as usize + count as usize) {
        return u32::MAX;
    }
    // HINST_COMMCTRL's standard bitmaps: blank buttons.
    let bitmap = if instance == u32::MAX {
        0
    } else if instance == 0 {
        id
    } else {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName("LoadBitmapA".into()), &[instance, id], 0)
            .map(|o| o.value)
            .unwrap_or(0)
    };
    let mut images = match gdi::bitmap_pixels(ctx, memory, bitmap) {
        Some(surface) => {
            // Bitmap button images use the top-left grey as see-through.
            let shared = ctx.shared.borrow();
            let template = shared.ext.get::<ImageLists>().get(&list).cloned().unwrap_or_default();
            split(&template, &surface, None, Some(0xC0C0C0))
        }
        None => Vec::new(),
    };
    images.resize(count as usize, IconImage { width: bw, height: bh, pixels: vec![None; bw.max(0) as usize * bh.max(0) as usize] });
    if let Some(l) = ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().get_mut(&list) {
        l.push(images);
    }
    with_toolbar(ctx, hwnd, |t| {
        let first = t.added_images;
        t.added_images += count;
        first
    })
}

/// The images' size made `size` (TB_SETBITMAPSIZE, TB_SETIMAGELIST,
/// the standard images added): the buttons the images and the padding
/// across, smaller too, a TBSTYLE_LIST toolbar's the old images' width
/// and 4 more, labels or none; their height what the labels and the
/// images make it. The same size again changes nothing (#730: the button
/// size TB_SETBUTTONSIZE gave stays). Windows Server 2022 and 2025,
/// comctl32 version 5 (#1008, bars1008.c, run 50509578644; #1028,
/// nc1018.c, run 50516485587): 0 x 0 and 1 x 1 make buttons 8 x 7, 20 x
/// 10 27 x 16, from the 23 x 22 a toolbar starts with; a TBSTYLE_LIST
/// one's 16 x 15 after 16 43 x 21, 8 x 8 after 20 39 x 21 with labels.
/// Returns whether the size changed.
fn set_bitmap_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, size: (i32, i32)) -> bool {
    let m = metrics(ctx, hwnd);
    let m = Metrics { bitmap: size, ..m };
    let rows = text_rows(ctx, &with_toolbar(ctx, hwnd, |t| t.clone()), &m);
    let changed = with_toolbar(ctx, hwnd, |t| {
        let old = t.bitmap_size;
        if size == old {
            return false;
        }
        t.bitmap_size = size;
        let height = if has_labels(t) { calc_size(t, &m, rows).1 } else { size.1 + t.padding.1 };
        t.button_size = (size.0 + t.padding.0 + if m.list { old.0 + LIST_GAP } else { 0 }, height);
        true
    });
    if changed {
        auto_size(ctx, memory, hwnd);
        invalidate(ctx, hwnd);
    }
    changed
}

pub fn toolbar_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // Its tooltip (TBSTYLE_TOOLTIPS, #729).
    if let Some(answer) = crate::win32::tooltips::toolbar_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    let wide_text = matches!(msg, 0x444 | 0x443 | 0x43F | 0x440 | 0x44D | 0x44B);
    // A structure, text or buffer lParam whole, as the program's
    // SendMessage gives it: a 64-bit program's may be above 4 GiB (#2076).
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    match msg {
        // WM_NCCREATE (#780).
        // A TBSTYLE_LIST toolbar's buttons start 4 wider, 27 x 22
        // (#1028; nc1018.c, run 50516485587: not when TB_SETSTYLE or
        // SetWindowLong gives it the style later).
        user::WM_NCCREATE => {
            let given = (at != 0).then(|| crate::win32::x64::View::new_at(memory, &crate::win32::x64::CREATESTRUCT, at).get32(memory, 8));
            created_style(ctx, memory, hwnd, given);
            sync_divider(ctx, hwnd);
            if style_of(ctx, hwnd) & TBSTYLE_LIST != 0 {
                with_toolbar(ctx, hwnd, |t| t.button_size = (23 + LIST_GAP, 22));
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        0x0001 => {
            // WM_CREATE: the owner is the parent; the labels' font the
            // bars' own (#985).
            let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
            with_toolbar(ctx, hwnd, |t| t.parent = parent);
            give_bar_font(ctx, hwnd);
            // The parent asked WM_NOTIFYFORMAT (#1296; tb1296.c, run
            // 50988969783, comctl32 versions 5 and 6).
            if parent != 0 {
                user::send(ctx, memory, parent, 0x0055 /* WM_NOTIFYFORMAT */, hwnd, 3 /* NF_QUERY */);
            }
            0
        }
        0x0002 => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().toolbars.remove(&hwnd);
            0
        }
        0x000F => {
            paint_toolbar(ctx, memory, hwnd);
            0
        }
        0x0014 => 1,
        // WM_SETFONT (TOOLBAR_SetFont, #750): the labels are measured
        // again in the font (0: the default) and the buttons sized to
        // them; WM_GETFONT gives it back (DefWindowProc keeps it).
        user::WM_SETFONT => {
            let old = metrics(ctx, hwnd).text_height;
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            font_changed(ctx, hwnd, old);
            remeasure(ctx, memory, hwnd);
            0
        }
        // WM_SIZE from the parent: follow it.
        0x0005 => {
            if style_of(ctx, hwnd) & (CCS_NORESIZE | CCS_NOPARENTALIGN) == 0 {
                let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap_or(0);
                let width = client(ctx, parent).0;
                if client(ctx, hwnd).0 != width {
                    auto_size(ctx, memory, hwnd);
                }
            }
            invalidate(ctx, hwnd);
            0
        }
        // WM_MOUSEMOVE: the button under the pointer is hot (#751).
        0x0200 => {
            mouse_moved(ctx, memory, hwnd, lparam);
            0
        }
        // WM_MOUSELEAVE: none is hot, unless anchored (Wine's
        // TOOLBAR_LeaveNotify).
        0x02A3 => {
            if with_toolbar(ctx, hwnd, |t| t.hot.is_some() && !t.anchor) {
                set_hot(ctx, memory, hwnd, None, HICF_MOUSE);
            }
            0
        }
        // WM_LBUTTONDOWN / DBLCLK: press a button.
        0x0201 | 0x0203 => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            let rects = rects(ctx, hwnd);
            let hit = rects.iter().position(|r| r.contains(x, y));
            let left = msg == 0x0201;
            let Some(index) = hit else {
                // Off the buttons: NM_LDOWN with -1, NM_CLICK at the
                // release (`toolbar_mouse`, #2222).
                if left {
                    with_toolbar(ctx, hwnd, |t| t.left_down = Some(-1));
                    toolbar_mouse::tell_mouse(ctx, memory, hwnd, toolbar_mouse::NM_LDOWN, -1, (x, y));
                }
                return 0;
            };
            let button = with_toolbar(ctx, hwnd, |t| t.buttons[index].clone());
            if button.style & BTNS_SEP != 0 || button.state & TBSTATE_ENABLED == 0 {
                return 0;
            }
            let arrow_hit = button.style & BTNS_WHOLEDROPDOWN != 0
                || (button.style & BTNS_DROPDOWN != 0
                    && (with_toolbar(ctx, hwnd, |t| t.ex_style & TBSTYLE_EX_DRAWDDARROWS == 0)
                        || x >= rects[index].right - DROPDOWN_ARROW));
            if arrow_hit {
                // TBN_DROPDOWN with an NMTOOLBAR: header, item, TBBUTTON, text, rect.
                let (parent, id) = notify_parent(ctx, hwnd);
                let block = user::scratch(ctx, 112);
                let r = rects[index];
                // NMTOOLBAR in the process's layout.
                let _ = memory.write_bytes(block, &[0u8; 112]);
                let view = crate::win32::x64::View::new(memory, &crate::win32::x64::NMTOOLBAR, block);
                for (index, value) in [
                    (0, hwnd),
                    (1, id),
                    (2, TBN_DROPDOWN),
                    (4, button.command),
                    (6, button.image as u32),
                    (7, button.command),
                    (8, button.state as u32),
                    (9, button.style as u32),
                ] {
                    view.set(memory, index, value);
                }
                // (dwData whole, #2082.)
                view.set_wide(memory, 10, button.data);
                let _ = gdi::write_rect(memory, view.at(14), r);
                with_toolbar(ctx, hwnd, |t| t.buttons[index].state |= TBSTATE_PRESSED);
                invalidate(ctx, hwnd);
                user::send(ctx, memory, parent, WM_NOTIFY, id, block);
                with_toolbar(ctx, hwnd, |t| {
                    if let Some(b) = t.buttons.get_mut(index) {
                        b.state &= !TBSTATE_PRESSED;
                    }
                });
                invalidate(ctx, hwnd);
                user::free_scratch(ctx, block);
                // Then NM_LDOWN, and NM_CLICK at the release (#2222).
                if left && user::is_window(ctx, hwnd) {
                    with_toolbar(ctx, hwnd, |t| t.left_down = Some(button.command as i32));
                    toolbar_mouse::tell_mouse(ctx, memory, hwnd, toolbar_mouse::NM_LDOWN, button.command as i32, (x, y));
                }
                return 0;
            }
            // TBN_BEGINDRAG, NM_LDOWN; NM_CLICK at the release (#2222).
            if left {
                with_toolbar(ctx, hwnd, |t| t.left_down = Some(button.command as i32));
                toolbar_mouse::tell_drag(ctx, memory, hwnd, toolbar_mouse::TBN_BEGINDRAG, button.command);
                toolbar_mouse::tell_mouse(ctx, memory, hwnd, toolbar_mouse::NM_LDOWN, button.command as i32, (x, y));
                if !user::is_window(ctx, hwnd) {
                    return 0;
                }
            }
            with_toolbar(ctx, hwnd, |t| {
                t.pressed = Some(index);
                t.buttons[index].state |= TBSTATE_PRESSED;
            });
            ctx.shared.borrow_mut().gui.capture = hwnd;
            invalidate(ctx, hwnd);
            0
        }
        // WM_LBUTTONUP: a click when released over the pressed button.
        0x0202 => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            {
                let mut shared = ctx.shared.borrow_mut();
                if shared.gui.capture == hwnd {
                    shared.gui.capture = 0;
                }
            }
            let Some(index) = with_toolbar(ctx, hwnd, |t| t.pressed.take()) else {
                // (After a drop-down's or a press off the buttons: NM_CLICK.)
                toolbar_mouse::left_up_click(ctx, memory, hwnd, lparam);
                return 0;
            };
            // A press of a button: NM_RELEASEDCAPTURE and TBN_ENDDRAG
            // before its WM_COMMAND, NM_CLICK after it (#2222).
            let pressed_command = with_toolbar(ctx, hwnd, |t| t.buttons.get(index).map(|b| b.command));
            if let Some(command) = pressed_command {
                toolbar_mouse::tell_released(ctx, memory, hwnd);
                toolbar_mouse::tell_drag(ctx, memory, hwnd, toolbar_mouse::TBN_ENDDRAG, command);
                if !user::is_window(ctx, hwnd) {
                    return 0;
                }
            }
            let inside = rects(ctx, hwnd).get(index).is_some_and(|r| r.contains(x, y));
            let command = with_toolbar(ctx, hwnd, |t| {
                let group: Vec<usize> = group_of(t, index);
                let button = &mut t.buttons[index];
                button.state &= !TBSTATE_PRESSED;
                if !inside {
                    return None;
                }
                if button.style & BTNS_CHECK != 0 {
                    if button.style & BTNS_GROUP != 0 {
                        for other in group {
                            t.buttons[other].state &= !TBSTATE_CHECKED;
                        }
                        t.buttons[index].state |= TBSTATE_CHECKED;
                    } else {
                        button.state ^= TBSTATE_CHECKED;
                    }
                }
                Some(t.buttons[index].command)
            });
            invalidate(ctx, hwnd);
            if let Some(command) = command {
                let (parent, _) = notify_parent(ctx, hwnd);
                user::send(ctx, memory, parent, WM_COMMAND, command & 0xFFFF, hwnd);
            }
            if user::is_window(ctx, hwnd) {
                toolbar_mouse::left_up_click(ctx, memory, hwnd, lparam);
            }
            0
        }
        // WM_RBUTTONUP: NM_RCLICK (#2222), then DefWindowProc's
        // WM_CONTEXTMENU as before.
        0x0205 => {
            toolbar_mouse::right_up(ctx, memory, hwnd, lparam);
            if !user::is_window(ctx, hwnd) {
                return 0;
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // TB_ENABLEBUTTON, TB_CHECKBUTTON, TB_PRESSBUTTON, TB_HIDEBUTTON,
        // TB_INDETERMINATE, TB_MARKBUTTON (#769)
        0x401..=0x406 => {
            let Some(index) = index_of(ctx, hwnd, wparam) else { return 0 };
            let bit = [TBSTATE_ENABLED, TBSTATE_CHECKED, TBSTATE_PRESSED, TBSTATE_HIDDEN, TBSTATE_INDETERMINATE, TBSTATE_MARKED][(msg - 0x401) as usize];
            with_toolbar(ctx, hwnd, |t| {
                let state = &mut t.buttons[index].state;
                if lparam & 0xFFFF != 0 { *state |= bit } else { *state &= !bit }
            });
            if msg == 0x404 {
                auto_size_if_needed(ctx, memory, hwnd);
            }
            invalidate(ctx, hwnd);
            1
        }
        // TB_ISBUTTONENABLED .. TB_ISBUTTONHIGHLIGHTED
        0x409..=0x40E => {
            // (-1 for a command no button has, #2222.)
            let Some(index) = index_of(ctx, hwnd, wparam) else { return u32::MAX };
            let bit = [TBSTATE_ENABLED, TBSTATE_CHECKED, TBSTATE_PRESSED, TBSTATE_HIDDEN, 0x10, 0x80][(msg - 0x409) as usize];
            // The state's bit itself, not 1: TB_ISBUTTONENABLED 4,
            // INDETERMINATE 16, HIGHLIGHTED 128 (#2222; tb2222.c, run
            // 51830375876, both versions).
            with_toolbar(ctx, hwnd, |t| u32::from(t.buttons[index].state & bit))
        }
        // TB_SETSTATE, TB_GETSTATE
        0x411 => {
            let Some(index) = index_of(ctx, hwnd, wparam) else { return 0 };
            let was_hidden = with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.buttons[index].state, lparam as u8) & TBSTATE_HIDDEN);
            if was_hidden != lparam as u8 & TBSTATE_HIDDEN {
                recalc(ctx, memory, hwnd);
            }
            invalidate(ctx, hwnd);
            1
        }
        0x412 => index_of(ctx, hwnd, wparam).map(|i| with_toolbar(ctx, hwnd, |t| t.buttons[i].state as u32)).unwrap_or(u32::MAX),
        // TB_ADDBITMAP
        0x413 => add_bitmap(ctx, memory, hwnd, wparam, at),
        // TB_ADDBUTTONSA/W, TB_INSERTBUTTONA/W
        0x414 | 0x444 | 0x415 | 0x443 => {
            let strings = with_toolbar(ctx, hwnd, |t| t.strings.clone());
            let wide = msg == 0x444 || msg == 0x443;
            let size = button_size(memory);
            let new: Vec<Button> = if msg == 0x414 || msg == 0x444 {
                (0..wparam.min(1024)).map(|i| read_button(memory, at + u64::from(i * size), wide, &strings)).collect()
            } else {
                vec![read_button(memory, at, wide, &strings)]
            };
            let (at, count) = with_toolbar(ctx, hwnd, |t| {
                let at = if msg == 0x414 || msg == 0x444 { t.buttons.len() } else { (wparam as usize).min(t.buttons.len()) };
                let count = new.len();
                for (offset, button) in new.into_iter().enumerate() {
                    t.buttons.insert(at + offset, button);
                }
                // The hot button stays the same button.
                t.hot = t.hot.map(|h| if h >= at { h + count } else { h });
                (at, count)
            });
            // Labels size the buttons (TOOLBAR_InternalInsertButtonsT).
            added(ctx, hwnd, at, count);
            recalc_widths(ctx, memory, hwnd);
            auto_size_if_needed(ctx, memory, hwnd);
            crate::win32::tooltips::toolbar_buttons_changed(ctx, hwnd);
            let _ = wide_text;
            1
        }
        // TB_DELETEBUTTON
        0x416 => {
            // The parent told first (TBN_DELETINGBUTTON, #2222).
            if let Some(button) = with_toolbar(ctx, hwnd, |t| t.buttons.get(wparam as usize).cloned()) {
                toolbar_mouse::tell_deleting(ctx, memory, hwnd, &button);
                if !user::is_window(ctx, hwnd) {
                    return 0;
                }
            }
            let removed = with_toolbar(ctx, hwnd, |t| {
                let index = wparam as usize;
                if index >= t.buttons.len() {
                    return false;
                }
                t.buttons.remove(index);
                t.hot = t.hot.and_then(|h| match h.cmp(&index) {
                    std::cmp::Ordering::Less => Some(h),
                    std::cmp::Ordering::Equal => None,
                    std::cmp::Ordering::Greater => Some(h - 1),
                });
                true
            });
            if removed {
                crate::win32::tooltips::toolbar_buttons_changed(ctx, hwnd);
            }
            invalidate(ctx, hwnd);
            u32::from(removed)
        }
        // TB_GETBUTTON
        0x417 => {
            let Some(button) = with_toolbar(ctx, hwnd, |t| t.buttons.get(wparam as usize).cloned()) else { return 0 };
            // (The TBBUTTON whole, its dwData all of it, #2082: dwData
            // at 16, iString at 24 on x64.)
            crate::win32::x64::write_struct_at(memory, &TBBUTTON, at, &[button.image as u32, button.command, button.state as u32, button.style as u32, 0, 0, 0]);
            crate::win32::x64::View::new_at(memory, &TBBUTTON, at).set_wide(memory, 5, button.data);
            1
        }
        // TB_BUTTONCOUNT, TB_COMMANDTOINDEX
        0x418 => with_toolbar(ctx, hwnd, |t| t.buttons.len() as u32),
        0x419 => index_of(ctx, hwnd, wparam).map(|i| i as u32).unwrap_or(u32::MAX),
        // TB_ADDSTRINGA/W: a resource string or a list of NUL-separated strings.
        0x41C | 0x44D => {
            let wide = msg == 0x44D;
            let mut added = Vec::new();
            // (The list whole, #2076: a 64-bit program's above 4 GiB may
            // have a low half under 0x10000.)
            if wparam == 0 && at >= 0x10000 {
                let mut va = at;
                loop {
                    // (Each string's length in its own characters.)
                    let (text, length) = if wide {
                        let units = unicode::read_wstr_at(memory, va);
                        let length = units.len() as u64 * 2;
                        (units, length)
                    } else {
                        let bytes = crate::win32::read_cstr_at(memory, va);
                        let length = bytes.len() as u64;
                        (unicode::ansi_to_wide(&bytes), length)
                    };
                    if text.is_empty() || added.len() >= 1024 {
                        break;
                    }
                    va += length + if wide { 2 } else { 1 };
                    added.push(text);
                }
            }
            let added_any = !added.is_empty();
            let first = with_toolbar(ctx, hwnd, |t| {
                let first = t.strings.len() as u32;
                t.strings.extend(added);
                first
            });
            if added_any {
                strings_added(ctx, hwnd);
                remeasure(ctx, memory, hwnd);
            }
            first
        }
        // TB_HITTEST(0, POINT*)
        // (The POINT, RECTs and SIZE of these whole, #2082.)
        0x445 => {
            use crate::win32::GuestMemoryAt;
            let (x, y) = (memory.read_u32_at(at).unwrap_or(0) as i32, memory.read_u32_at(at + 4).unwrap_or(0) as i32);
            let rects = rects(ctx, hwnd);
            let kinds: Vec<(bool, bool)> = with_toolbar(ctx, hwnd, |t| t.buttons.iter().map(|b| (b.style & BTNS_SEP != 0, b.state & TBSTATE_HIDDEN != 0)).collect());
            hit_test(&rects, &kinds, style_of(ctx, hwnd) & TBSTYLE_FLAT != 0, x, y) as u32
        }
        // TB_GETITEMRECT(index), TB_GETRECT(command)
        0x41D | 0x433 => {
            let index = if msg == 0x41D { Some(wparam as usize) } else { index_of(ctx, hwnd, wparam) };
            // A hidden button has none: TB_GETITEMRECT fails, the rectangle
            // left as it was (#2222; tb2222.c, run 51827440447).
            if msg == 0x41D && index.is_some_and(|i| with_toolbar(ctx, hwnd, |t| t.buttons.get(i).is_some_and(|b| b.state & TBSTATE_HIDDEN != 0))) {
                return 0;
            }
            match index.and_then(|i| rects(ctx, hwnd).get(i).copied()) {
                Some(rect) => {
                    let _ = gdi::write_rect_at(memory, at, rect);
                    1
                }
                None => 0,
            }
        }
        // TB_BUTTONSTRUCTSIZE
        0x41E => 0,
        // TB_SETBUTTONSIZE, TB_SETBITMAPSIZE
        0x41F | 0x420 => {
            let size = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32);
            if msg == 0x41F {
                // Never smaller than the images and their padding.
                // (TB_SETPADDING's padding, #1040: 5 x 5 after a padding
                // of 20 x 10 makes buttons 36 x 26.)
                with_toolbar(ctx, hwnd, |t| t.button_size = (size.0.max(t.bitmap_size.0 + t.padding.0), size.1.max(t.bitmap_size.1 + t.padding.1)));
                return 1;
            }
            // A side of 0 is 1, -1 keeps that side.
            let old = with_toolbar(ctx, hwnd, |t| t.bitmap_size);
            let size = (if size.0 == 0xFFFF { old.0 } else { size.0.max(1) }, if size.1 == 0xFFFF { old.1 } else { size.1.max(1) });
            set_bitmap_size(ctx, memory, hwnd, size);
            1
        }
        // TB_AUTOSIZE
        0x421 => {
            auto_size(ctx, memory, hwnd);
            0
        }
        // TB_GETTOOLTIPS, TB_SETTOOLTIPS
        0x423 => 0,
        0x424 => 0,
        // TB_SETPARENT
        0x425 => with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.parent, wparam)),
        // TB_SETROWS, TB_GETROWS
        0x427 => 0,
        0x428 => {
            let rects = rects(ctx, hwnd);
            let tops: std::collections::BTreeSet<i32> = rects.iter().filter(|r| !r.is_empty()).map(|r| r.top).collect();
            tops.len().max(1) as u32
        }
        // TB_SETINDENT
        0x42F => {
            with_toolbar(ctx, hwnd, |t| t.indent = wparam as i32);
            1
        }
        // TB_SETIMAGELIST / GET, hot and disabled lists. The images'
        // size becomes the list's, or 1 x 1 without one, as
        // TB_SETBITMAPSIZE makes it (`set_bitmap_size`). Windows Server
        // 2022 and 2025, comctl32 versions 5 and 6 (#1040;
        // `scripts/windows-oracle/tb1040.c`, run 50547136013): a toolbar
        // with a list of 24 x 24 has buttons 31 x 30, with labels or
        // not, a TBSTYLE_LIST one's 51 x 30 (the old 16, 4 and 7 more);
        // TB_SETIMAGELIST 0 makes them 8 x 7 (8 x 23 with a line of
        // labels), a TBSTYLE_LIST one's 36 x 7.
        0x430 => {
            let old = with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.image_list, lparam));
            let size = ctx.shared.borrow().ext.get::<ImageLists>().get(&lparam).filter(|_| lparam != 0).map(|l| (l.width, l.height));
            if !set_bitmap_size(ctx, memory, hwnd, size.unwrap_or((1, 1))) {
                recalc(ctx, memory, hwnd);
            }
            old
        }
        // (The one TB_ADDBITMAP made when none was set: #1040, tb1040.c,
        // its image list 16 x 16 after the standard images.)
        0x431 => with_toolbar(ctx, hwnd, |t| if t.image_list != 0 { t.image_list } else { t.own_list }),
        0x434 => {
            let old = with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.hot_list, lparam));
            invalidate(ctx, hwnd);
            old
        }
        0x435 => with_toolbar(ctx, hwnd, |t| t.hot_list),
        0x436 => with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.disabled_list, lparam)),
        0x437 => with_toolbar(ctx, hwnd, |t| t.disabled_list),
        // TB_SETSTYLE: the toolbar's own style, all of it as given (none of
        // it added or kept: TBSTYLE_TRANSPARENT goes unless it is there);
        // the window's stays and nothing is told (#2342; tb2342.c `set`
        // and `show`, run 51916797299, both versions).
        0x438 => {
            with_toolbar(ctx, hwnd, |t| t.style = Some(lparam));
            sync_divider(ctx, hwnd);
            invalidate(ctx, hwnd);
            0
        }
        // WM_STYLECHANGED: SetWindowLong's style is the toolbar's own from
        // then on, as given (#2342); CCS_NODIVIDER given or taken (#1027).
        user::WM_STYLECHANGED => {
            if wparam as i32 == -16 && at != 0 {
                let new = memory.read_u32_at(at + 4).unwrap_or(0);
                with_toolbar(ctx, hwnd, |t| t.style = Some(new));
            }
            sync_divider(ctx, hwnd);
            invalidate(ctx, hwnd);
            0
        }
        // TB_GETSTYLE: the toolbar's own style, whole, WS_CHILD and the
        // WS_VISIBLE it was made with too (#2222; tb2222.c, run
        // 51827440447: 50000001, 50008801); ShowWindow does not change it
        // (#2342).
        0x439 => style_of(ctx, hwnd),
        // TB_GETBUTTONSIZE
        0x43A => {
            let m = metrics(ctx, hwnd);
            with_toolbar(ctx, hwnd, |t| {
                let room = arrow_room(t, &m);
                ((t.button_size.0 + room.0) as u32 & 0xFFFF) | (((t.button_size.1 + room.1) as u32) << 16)
            })
        }
        // TB_SETBUTTONWIDTH(MAKELPARAM(min, max)), TB_SETMAXTEXTROWS(rows):
        // the buttons measured again; TB_GETTEXTROWS.
        // (The same limits again measure nothing: #1028, nc1018.c, run
        // 50517496642.)
        0x43B | 0x43C => {
            let changed = with_toolbar(ctx, hwnd, |t| {
                if msg == 0x43B {
                    let limits = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
                    let changed = limits != (t.cx_min, t.cx_max);
                    (t.cx_min, t.cx_max) = limits;
                    // (Version 6's lines are the font's again, #1086.)
                    if changed {
                        t.line = 0;
                    }
                    changed
                } else {
                    t.max_text_rows = wparam as i32;
                    true
                }
            });
            if changed {
                remeasure(ctx, memory, hwnd);
            }
            1
        }
        0x43D => with_toolbar(ctx, hwnd, |t| t.max_text_rows as u32),
        // TB_GETBUTTONINFOW/A, TB_SETBUTTONINFOW/A
        0x43F | 0x441 | 0x440 | 0x442 => {
            let wide = msg == 0x43F || msg == 0x440;
            // (In the process's layout: lParam and pszText pointer-sized.)
            let info = crate::win32::x64::View::new_at(memory, &TBBUTTONINFO, at);
            let mask = info.get32(memory, 1);
            let index = if mask & 0x8000_0000 != 0 { Some(wparam as usize) } else { index_of(ctx, hwnd, wparam) };
            let Some(index) = index.filter(|i| with_toolbar(ctx, hwnd, |t| *i < t.buttons.len())) else {
                return u32::MAX;
            };
            if msg == 0x43F || msg == 0x441 {
                let button = with_toolbar(ctx, hwnd, |t| t.buttons[index].clone());
                if mask & 0x20 != 0 {
                    info.set(memory, 2, button.command);
                }
                if mask & 0x1 != 0 {
                    info.set(memory, 3, button.image as u32);
                }
                if mask & 0x4 != 0 {
                    info.set(memory, 4, button.state as u32);
                }
                if mask & 0x8 != 0 {
                    info.set(memory, 5, button.style as u32);
                }
                if mask & 0x40 != 0 {
                    // A separator's own width; a button's as laid out
                    // where that is its own, 0 where it is the
                    // toolbar's (#1086; tb1086.c, run 50801590477).
                    let m = metrics(ctx, hwnd);
                    let own = button.cx != 0 || button.style & BTNS_AUTOSIZE != 0 || with_toolbar(ctx, hwnd, |t| textless_width(t, &m, &button)).is_some();
                    let width = if button.style & BTNS_SEP != 0 {
                        button.cx
                    } else if own {
                        rects(ctx, hwnd).get(index).map(|r| r.width()).unwrap_or(0)
                    } else {
                        0
                    };
                    info.set(memory, 6, width as u32 & 0xFFFF);
                }
                if mask & 0x10 != 0 {
                    // (lParam whole, #2082.)
                    info.set_wide(memory, 7, button.data);
                }
                if mask & 0x2 != 0 {
                    let (va, capacity) = (info.get(memory, 8), info.get32(memory, 9));
                    // Version 5 answers a label that is a string's
                    // number with none, version 6 with the string (#1184;
                    // tb1184.c, run 50819001280; TB_GETBUTTONTEXT
                    // answers it in both).
                    let own = button.string.is_none() || ctx.shared.borrow().uxtheme.themed;
                    write_units(memory, va, capacity as usize, if own { &button.text } else { &[] }, wide);
                }
                index as u32
            } else {
                let command = info.get32(memory, 2);
                let image = info.get32(memory, 3) as i32;
                let flags = [info.get32(memory, 4) as u8, info.get32(memory, 5) as u8];
                let data = info.get(memory, 7);
                let cx = info.get32(memory, 6) as u16 as i32;
                let text_va = info.get(memory, 8);
                let text = (mask & 0x2 != 0 && text_va >= 0x10000).then(|| read_units(memory, text_va, wide));
                let measured = text.is_some();
                let measure = with_toolbar(ctx, hwnd, |t| {
                    let button = &mut t.buttons[index];
                    let was = button.style & BTNS_AUTOSIZE != 0;
                    if mask & 0x20 != 0 {
                        button.command = command;
                    }
                    if mask & 0x1 != 0 {
                        button.image = image;
                    }
                    if mask & 0x4 != 0 {
                        button.state = flags[0];
                    }
                    if mask & 0x8 != 0 {
                        button.style = flags[1];
                    }
                    if mask & 0x10 != 0 {
                        button.data = data;
                    }
                    if mask & 0x40 != 0 {
                        button.cx = cx;
                    }
                    if let Some(text) = text {
                        button.text = text;
                        (button.string, button.late) = (None, false);
                    }
                    // What measures a BTNS_AUTOSIZE button again: a
                    // label, the style given, a width of 0 (#1086,
                    // `measure_autosize`).
                    let is = button.style & BTNS_AUTOSIZE != 0;
                    is && (measured || !was || (mask & 0x40 != 0 && cx == 0))
                });
                if measured {
                    measure_labels(ctx, hwnd, index, 1);
                }
                if measure {
                    let m = metrics(ctx, hwnd);
                    with_toolbar(ctx, hwnd, |t| measure_autosize(t, &m, Some(index)));
                }
                invalidate(ctx, hwnd);
                1
            }
        }
        // TB_GETBUTTONTEXTA/W(command, buffer): the label's length in the
        // message's characters (-1 for no such button); the label into
        // the buffer when one is given. -1 too for a button whose iString
        // numbers a string the toolbar does not have (#1184; tb1184.c,
        // run 50819001280, versions 5 and 6).
        0x42D | 0x44B => {
            let Some(index) = index_of(ctx, hwnd, wparam) else { return u32::MAX };
            let (text, missing) = with_toolbar(ctx, hwnd, |t| {
                let button = &t.buttons[index];
                (button.text.clone(), button.string.is_some_and(|n| n >= t.strings.len()))
            });
            if missing {
                return u32::MAX;
            }
            let wide = msg == 0x44B;
            let length = if wide { text.len() } else { unicode::wide_to_ansi(&text).len() };
            if at != 0 {
                write_units(memory, at, length + 1, &text, wide);
            }
            length as u32
        }
        // TB_GETSTRINGA/W(MAKEWPARAM(capacity, index), buffer): a string
        // TB_ADDSTRING added; its length, -1 for none.
        0x45C | 0x45B => {
            let Some(text) = with_toolbar(ctx, hwnd, |t| t.strings.get((wparam >> 16) as usize).cloned()) else { return u32::MAX };
            let wide = msg == 0x45B;
            let capacity = (wparam & 0xFFFF) as usize;
            if at != 0 && capacity > 0 {
                return write_units(memory, at, capacity, &text, wide) as u32;
            }
            if wide { text.len() as u32 } else { unicode::wide_to_ansi(&text).len() as u32 }
        }
        // TB_GETHOTITEM: the hot button's index (-1 for none, and always
        // in a toolbar neither flat nor themed, as Wine has it).
        0x447 => match with_toolbar(ctx, hwnd, |t| t.hot) {
            Some(index) if tracks_hot(ctx, hwnd) => index as u32,
            _ => u32::MAX,
        },
        // TB_SETHOTITEM(index), TB_SETHOTITEM2(index, HICF_* flags): the
        // previous hot button's index (-1: none); an index past the
        // buttons changes nothing, a negative one makes none hot.
        0x448 | 0x45E => {
            // A toolbar neither flat nor themed has no hot button: -1,
            // and nothing told (#2236; tb2222.c, run 51851142525,
            // version 5's "plain": "tb TB_SETHOTITEM 2 0 -> -1", "tb
            // TB_SETHOTITEM -1 0 -> -1", no TBN_HOTITEMCHANGE).
            if !tracks_hot(ctx, hwnd) {
                return u32::MAX;
            }
            let (old, count) = with_toolbar(ctx, hwnd, |t| (t.hot, t.buttons.len()));
            let index = wparam as i32;
            if index >= 0 && index as usize >= count {
                return old.map_or(u32::MAX, |i| i as u32);
            }
            let reason = if msg == 0x45E { lparam } else { HICF_OTHER };
            set_hot(ctx, memory, hwnd, usize::try_from(index).ok(), reason);
            old.map_or(u32::MAX, |i| i as u32)
        }
        // TB_SETANCHORHIGHLIGHT (the old setting), TB_GETANCHORHIGHLIGHT.
        0x449 => u32::from(with_toolbar(ctx, hwnd, |t| std::mem::replace(&mut t.anchor, wparam != 0))),
        0x44A => u32::from(with_toolbar(ctx, hwnd, |t| t.anchor)),
        // TB_GETMAXSIZE
        0x453 => {
            // Version 6: where the buttons end. Version 5: the buttons'
            // common width for each and 8 for a separator, whatever
            // their own widths are. The height is the rows', without
            // the room above them. Windows Server 2022 and 2025 (#2236;
            // tb2222.c, run 51851142525): six buttons of 42 x 38 and a
            // separator 6 wide, ending at 258 and 40, give 260 x 38 in
            // version 5 and 258 x 38 in version 6; two of 42, the second
            // 51 wide for its arrow, 84 and 93; BTNS_AUTOSIZE ones 45
            // wide where the size is 41, 82 and 90.
            let rects = rects(ctx, hwnd);
            let m = metrics(ctx, hwnd);
            let (right, bottom) = with_toolbar(ctx, hwnd, |t| max_size(t, &m, &rects));
            use crate::win32::GuestMemoryAt;
            let _ = memory.write_u32_at(at, right as u32);
            let _ = memory.write_u32_at(at + 4, bottom as u32);
            1
        }
        // TB_SETEXTENDEDSTYLE, TB_GETEXTENDEDSTYLE
        // (wParam a mask of the styles to change, 0 for all.)
        0x454 => {
            let old = with_toolbar(ctx, hwnd, |t| {
                let new = if wparam != 0 { (t.ex_style & !wparam) | (lparam & wparam) } else { lparam };
                std::mem::replace(&mut t.ex_style, new)
            });
            if (old ^ with_toolbar(ctx, hwnd, |t| t.ex_style)) & TBSTYLE_EX_MIXEDBUTTONS != 0 {
                remeasure(ctx, memory, hwnd);
                // (BTNS_AUTOSIZE buttons are measured with labels or
                // none, #1086.)
                let m = metrics(ctx, hwnd);
                with_toolbar(ctx, hwnd, |t| measure_autosize(t, &m, None));
            }
            invalidate(ctx, hwnd);
            old
        }
        0x455 => with_toolbar(ctx, hwnd, |t| t.ex_style),
        // TB_SETPADDING, TB_GETPADDING
        // TB_GETPADDING, TB_SETPADDING: the room around a button's image
        // and label, 7 x 6 at first; a side of -1 keeps it. TB_SETPADDING
        // answers the old one and leaves the buttons' size to what sizes
        // them next. Windows Server 2022 and 2025, comctl32 versions 5 and
        // 6 (#1040, tb1040.c, run 50547136013): a padding of 20 x 10, then
        // TB_SETBITMAPSIZE 20 x 10, makes buttons 40 x 20, a TBSTYLE_LIST
        // toolbar's 60 x 20; labelled buttons are 13 wider and 4 higher
        // than with 7 x 6.
        0x456 => with_toolbar(ctx, hwnd, |t| t.padding.0 as u16 as u32 | (t.padding.1 as u16 as u32) << 16),
        0x457 => with_toolbar(ctx, hwnd, |t| {
            let old = t.padding.0 as u16 as u32 | (t.padding.1 as u16 as u32) << 16;
            let (cx, cy) = (lparam & 0xFFFF, lparam >> 16);
            if cx != 0xFFFF {
                t.padding.0 = cx as i32;
            }
            if cy != 0xFFFF {
                t.padding.1 = cy as i32;
            }
            old
        }),
        // CCM_SETVERSION, CCM_GETVERSION
        0x2007 | 0x2008 => 5,
        0x400..=0x4FF => 0,
        // WM_SETREDRAW is the toolbar's own in comctl32 version 6: its
        // WS_VISIBLE stays, where DefWindowProc's (version 5's toolbar)
        // takes it (#2303, vis2303.c `controls`).
        user::WM_SETREDRAW if ctx.shared.borrow().uxtheme.themed => 0,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// A toolbar's buttons as its tooltip sees them (#729): command, place,
/// dwData, label and styles.
pub fn tip_buttons(ctx: &ApiContext, hwnd: u32) -> Vec<crate::win32::tooltips::TipButton> {
    let rects = rects(ctx, hwnd);
    with_toolbar(ctx, hwnd, |t| {
        t.buttons
            .iter()
            .zip(rects)
            .map(|(b, rect)| crate::win32::tooltips::TipButton { command: b.command, separator: b.style & BTNS_SEP != 0, rect, data: b.data, label: b.text.clone(), style: b.style, ex_style: t.ex_style })
            .collect()
    })
}

/// Where a toolbar's notifications go (TB_SETPARENT's window, else its
/// parent) and its id.
pub fn toolbar_notify_target(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    notify_parent(ctx, hwnd)
}

/// The checkable buttons in the same group as `index`.
fn group_of(toolbar: &Toolbar, index: usize) -> Vec<usize> {
    let in_group = |b: &Button| b.style & BTNS_GROUP != 0 && b.style & BTNS_CHECK != 0;
    let mut start = index;
    while start > 0 && in_group(&toolbar.buttons[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end + 1 < toolbar.buttons.len() && in_group(&toolbar.buttons[end + 1]) {
        end += 1;
    }
    (start..=end).collect()
}

fn auto_size_if_needed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let height = client(ctx, hwnd).1;
    if height == 0 {
        auto_size(ctx, memory, hwnd);
    } else {
        invalidate(ctx, hwnd);
    }
}
