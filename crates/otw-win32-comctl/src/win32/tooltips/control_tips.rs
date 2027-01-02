//! The tooltips a toolbar (TBSTYLE_TOOLTIPS) and a status bar (SBT_TOOLTIPS) make themselves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The tooltips controls make themselves ───────────────────────────────

/// A control's own tooltip (Wine's TOOLBAR_TooltipCreateControl, the
/// status bar's): a popup owned by the control, NM_TOOLTIPSCREATED to the
/// control's parent.
fn create_control_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, control: u32, notify_to: u32, id: u32) -> u32 {
    let params = user::CreateParams { class: "tooltips_class32".into(), style: WS_POPUP, parent: control, wide: true, ..Default::default() };
    let tip = user::create_window(ctx, memory, params);
    if tip == 0 {
        return 0;
    }
    with_control_tip(ctx, control, |c| c.tip = tip);
    if exists(ctx, notify_to) {
        let size = TOOLTIPSCREATED.size(memory.ptr_size() == 8);
        let block = user::scratch(ctx, size);
        if block != 0 {
            let view = View::new(memory, &TOOLTIPSCREATED, block);
            for (field, value) in [control, id, NM_TOOLTIPSCREATED, tip].into_iter().enumerate() {
                view.set(memory, field, value);
            }
            user::send(ctx, memory, notify_to, WM_NOTIFY, id, block);
            user::free_scratch(ctx, block);
        }
    }
    tip
}

/// The control's tools as its parts or buttons now are: (id, rect) each,
/// a callback; the others gone. The new ones get `flags` and go at the
/// end, the last of them first when `reversed`. Without `rects` the new
/// ones get an empty rect and the others keep theirs (a toolbar's tools
/// get their rects at its layout: `set_toolbar_rects`).
fn sync_tools(ctx: &ApiContext, tip: u32, control: u32, wanted: &[(u32, Rect)], flags: u32, reversed: bool, rects: bool) {
    if !is_tooltip(ctx, tip) {
        return;
    }
    with_tip(ctx, tip, |t| {
        let mut index = 0;
        while index < t.tools.len() {
            let tool = &t.tools[index];
            if tool.hwnd == control && tool.flags & TTF_IDISHWND == 0 && !wanted.iter().any(|&(id, _)| u64::from(id) == tool.id) {
                t.remove(index);
            } else {
                index += 1;
            }
        }
        let mut new = Vec::new();
        for &(id, rect) in wanted {
            let rect = if rects { rect } else { Rect::default() };
            match t.find(control, u64::from(id)) {
                Some(i) if rects => t.tools[i].rect = rect,
                Some(_) => {}
                None if !new.iter().any(|t: &Tool| t.id == u64::from(id)) => new.push(Tool { flags, hwnd: control, id: u64::from(id), rect, text: TipText::Callback, ..Tool::default() }),
                None => {}
            }
        }
        if reversed {
            new.reverse();
        }
        t.tools.extend(new);
    });
}

/// The mouse message relayed to a control's tooltip, as its TTM_RELAYEVENT.
fn relay_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, tip: u32, control: u32, msg: u32, lparam: u32) {
    if is_tooltip(ctx, tip) {
        relay(ctx, memory, tip, control, msg, lparam);
    }
}

/// TTN_GETDISPINFOW from control `hwnd`'s tooltip, forwarded to the
/// control's parent at a whole `NMTTDISPINFOW` address: the W one alone
/// while the control's format is Unicode (#1211; tip1211.c, run
/// 50837291482, comctl32 versions 5 and 6), else the A one alone, its
/// text brought back as UTF-16 (#2240, #2569; nf2240.c, run 52392383086:
/// a toolbar, a status bar, a trackbar, a tab control). Returns the
/// parent's answer.
pub(crate) fn forward_dispinfo_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, parent: u32, block: u64) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let view = View::new_at(memory, &DISPINFO_W, block);
    let id = view.get(memory, 1);
    if crate::win32::controls::sends_wide(ctx, hwnd) {
        return crate::win32::x64::with_whole(ctx, &[u64::from(WM_NOTIFY), id, block], || {
            user::send(ctx, memory, parent, WM_NOTIFY, id as u32, block as u32)
        });
    }
    let (from, hinst, flags, lparam) = (view.get32(memory, 0), view.get(memory, DI_HINST), view.get32(memory, DI_FLAGS), view.get(memory, DI_LPARAM));
    let a = new_dispinfo(ctx, memory, from, id, TTN_GETDISPINFOA, flags, lparam, false);
    if a == 0 {
        return 0;
    }
    let av = View::new(memory, &DISPINFO_A, a);
    av.set_wide(memory, DI_HINST, hinst);
    // (The text the control put in szText, a trackbar's position.)
    let own = view.at_whole(DI_SZTEXT);
    if view.get(memory, DI_TEXT) == own {
        let mut text = unicode::wide_to_ansi(&unicode::read_wstr_at(memory, own));
        text.truncate(79);
        text.push(0);
        let _ = memory.write_bytes(av.at(DI_SZTEXT), &text);
    }
    let answer = crate::win32::x64::with_whole(ctx, &[u64::from(WM_NOTIFY), id, u64::from(a)], || {
        user::send(ctx, memory, parent, WM_NOTIFY, id as u32, a)
    });
    let (hinst, flags, lparam) = (av.get(memory, DI_HINST), av.get32(memory, DI_FLAGS), av.get(memory, DI_LPARAM));
    view.set_wide(memory, DI_HINST, hinst);
    view.set(memory, DI_FLAGS, flags);
    view.set_wide(memory, DI_LPARAM, lparam);
    let raw = av.get(memory, DI_TEXT);
    if raw != 0 && raw < 0x10000 {
        view.set(memory, DI_TEXT, raw as u32);
    } else if raw != 0 && raw != callback_ptr(x64) {
        let units = unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, raw));
        if !units.is_empty() {
            set_dispinfo_text_at(ctx, memory, block, &units);
        }
    }
    user::free_scratch(ctx, a);
    answer
}

/// Text into an NMTTDISPINFOW: in its szText if it fits, else in a block
/// of the control's (kept until the next).
fn set_dispinfo_text_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u64, units: &[u16]) {
    let view = View::new_at(memory, &DISPINFO_W, block);
    if units.len() < 80 {
        let at = view.at_whole(DI_SZTEXT);
        unicode::write_wide_at(memory, at, units, true);
        view.set_wide(memory, DI_TEXT, at);
        return;
    }
    set_dispinfo_block_at(ctx, memory, block, units);
}

/// Text into a block of the control's (kept until the next), lpszText
/// pointing at it.
fn set_dispinfo_block_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u64, units: &[u16]) {
    let view = View::new_at(memory, &DISPINFO_W, block);
    let long = user::scratch(ctx, (units.len() as u32 + 1) * 2);
    if long != 0 {
        unicode::write_wide(memory, long, units, true);
        view.set(memory, DI_TEXT, long);
        // Freed when the next one is made (the tip copies it at once).
        let mut shared = ctx.shared.borrow_mut();
        let old = core::mem::replace(&mut shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tip_text_block, long);
        drop(shared);
        user::free_scratch(ctx, old);
    }
}

/// What a toolbar does about its tooltip (TBSTYLE_TOOLTIPS), before its
/// own procedure: made at the first mouse move over it (or TB_GETTOOLTIPS)
/// with a tool for each button, the mouse messages relayed to it, its
/// TTN_GETDISPINFO answered (TBN_GETINFOTIP, else the parent asked, else
/// a label TBSTYLE_EX_MIXEDBUTTONS hides; another tooltip's too);
/// WM_NOTIFYFORMAT answered Unicode. Some(answer) when the message is
/// taken.
pub fn toolbar_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    let tip = control_tip(ctx, hwnd).map_or(0, |c| c.tip);
    let wants = style_of(ctx, hwnd) & TBSTYLE_TOOLTIPS != 0;
    match msg {
        WM_MOUSEMOVE | 0x0201 | 0x0202 | 0x0204 | 0x0205 | 0x0207 | 0x0208 => {
            let tip = if tip == 0 && wants && msg == WM_MOUSEMOVE { create_toolbar_tip(ctx, memory, hwnd) } else { tip };
            trace(format_args!("toolbar {hwnd:#x} mouse {msg:#x} {lparam:#x}: tip {tip:#x}"));
            if tip != 0 {
                sync_toolbar(ctx, tip, hwnd);
                // (A toolbar has painted, so laid its buttons out, before
                // the pointer gets to it; one that has not yet does it
                // now, its tooltip finding the button by its rect.)
                set_toolbar_rects(ctx, tip, hwnd);
                relay_to(ctx, memory, tip, hwnd, msg, lparam);
            }
            None
        }
        // WM_MOUSELEAVE: version 6's tooltip (its own tool TTF_SUBCLASS)
        // is told too, and lets the tool go at once (tip1266.c, #1280).
        WM_MOUSELEAVE if tip != 0 && ctx.shared.borrow().uxtheme.themed => {
            relay_to(ctx, memory, tip, hwnd, msg, lparam);
            None
        }
        // WM_PAINT: the buttons laid out, their tools told where they are
        // (#1266).
        0x000F => {
            if tip != 0 {
                set_toolbar_rects(ctx, tip, hwnd);
            }
            None
        }
        WM_NOTIFY => {
            let (w_whole, at) = crate::win32::x64::relayed_params(ctx, WM_NOTIFY, wparam, lparam);
            if at == 0 {
                return None;
            }
            let view = View::new_at(memory, &crate::win32::x64::NMHDR, at);
            let (from, code) = (view.get32(memory, 0), view.get32(memory, 2));
            match code {
                // From any tooltip as from its own, TBSTYLE_TOOLTIPS or
                // not (#1296; tb1296.c, run 50988969783).
                TTN_GETDISPINFOW => Some(toolbar_dispinfo(ctx, memory, hwnd, at)),
                // Passed to the parent as it came, nothing asked before it
                // (#1211; tip1211.c, run 50837291482), for any id (#1296).
                TTN_GETDISPINFOA => {
                    let (parent, _) = crate::win32::commctrl::toolbar_notify_target(ctx, hwnd);
                    Some(if exists(ctx, parent) {
                        crate::win32::x64::with_whole(ctx, &[u64::from(WM_NOTIFY), w_whole, at], || {
                            user::send(ctx, memory, parent, WM_NOTIFY, wparam, lparam)
                        })
                    } else {
                        0
                    })
                }
                TTN_SHOW | TTN_POP if tip != 0 && from == tip => Some(0),
                _ => None,
            }
        }
        TB_GETTOOLTIPS => Some(if tip == 0 && wants { create_toolbar_tip(ctx, memory, hwnd) } else { tip }),
        TB_SETTOOLTIPS => {
            trace(format_args!("toolbar {hwnd:#x} TB_SETTOOLTIPS {wparam:#x}"));
            with_control_tip(ctx, hwnd, |c| c.tip = wparam);
            Some(0)
        }
        // WM_DESTROY: its tooltip goes with it.
        0x0002 => {
            drop_control_tip(ctx, memory, hwnd, tip);
            None
        }
        _ => None,
    }
}

fn drop_control_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, control: u32, tip: u32) {
    ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().control_tips.remove(&control);
    if exists(ctx, tip) {
        user::destroy_window(ctx, memory, tip);
    }
}

fn create_toolbar_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let (parent, id) = crate::win32::commctrl::toolbar_notify_target(ctx, hwnd);
    let tip = create_control_tip(ctx, memory, hwnd, parent, id);
    if tip != 0 && is_tooltip(ctx, tip) {
        // A tool for the toolbar itself first, then one for each button
        // there is, in their order (#1229; tip1229.c, run 50876821485).
        let themed = ctx.shared.borrow().uxtheme.themed;
        let flags = TTF_IDISHWND | TTF_UNICODE | if themed { TTF_SUBCLASS | TTF_ABSOLUTE } else { 0 };
        with_tip(ctx, tip, |t| t.tools.push(Tool { flags, hwnd, id: u64::from(hwnd), text: TipText::None, ..Tool::default() }));
        let wanted = toolbar_tools(ctx, hwnd);
        // Added with an empty rect, then given the buttons' rects at once
        // (TTM_NEWTOOLRECTW each, in the buttons' order: #1266;
        // tip1266.c, run 50884131277).
        sync_tools(ctx, tip, hwnd, &wanted, TTF_UNICODE, false, false);
        set_toolbar_rects(ctx, tip, hwnd);
    }
    tip
}

/// (command, rect) of each button but separators; a hidden button's
/// rect empty.
fn toolbar_tools(ctx: &ApiContext, hwnd: u32) -> Vec<(u32, Rect)> {
    crate::win32::commctrl::tip_buttons(ctx, hwnd)
        .into_iter()
        .filter(|b| !b.separator)
        .map(|b| (b.command, if b.rect.right <= b.rect.left || b.rect.bottom <= b.rect.top { Rect::default() } else { b.rect }))
        .collect()
}

/// The toolbar's tools once its tooltip is there: the tools of buttons
/// added go at the end, the last button's first, TTF_UNICODE (version 6:
/// and TTF_SUBCLASS); a deleted button's tool's place taken by the last
/// tool (#1229; tip1229.c, run 50876821485, comctl32 versions 5 and 6).
/// A new tool's rect is empty until the toolbar's next layout (#1266).
fn sync_toolbar(ctx: &ApiContext, tip: u32, hwnd: u32) {
    let wanted = toolbar_tools(ctx, hwnd);
    let flags = TTF_UNICODE | if ctx.shared.borrow().uxtheme.themed { TTF_SUBCLASS } else { 0 };
    sync_tools(ctx, tip, hwnd, &wanted, flags, true, false);
}

/// The toolbar tells its tooltip where its buttons are: each button's
/// tool gets the button's rect (a hidden one's empty), as Windows'
/// TTM_NEWTOOLRECTW for every button when it lays its buttons out at its
/// next WM_PAINT after buttons come, go, hide or change size, and when
/// its tooltip is made with buttons there; not at the change itself
/// (#1266; tip1266.c, run 50884131277, comctl32 versions 5 and 6).
/// The tooltip finds the tool under the pointer by these rects.
fn set_toolbar_rects(ctx: &ApiContext, tip: u32, hwnd: u32) {
    if !is_tooltip(ctx, tip) {
        return;
    }
    let wanted = toolbar_tools(ctx, hwnd);
    with_tip(ctx, tip, |t| {
        for (id, rect) in wanted {
            if let Some(i) = t.tools.iter().position(|tool| tool.flags & TTF_IDISHWND == 0 && tool.hwnd == hwnd && tool.id == u64::from(id)) {
                t.tools[i].rect = rect;
            }
        }
    });
}

/// Buttons added or deleted: the toolbar's tooltip's tools follow at
/// once (as Windows' do: TTM_GETTOOLCOUNT and TTM_ENUMTOOLS see them),
/// their rects at the next paint.
pub fn toolbar_buttons_changed(ctx: &ApiContext, hwnd: u32) {
    let tip = control_tip(ctx, hwnd).map_or(0, |c| c.tip);
    if tip != 0 {
        sync_toolbar(ctx, tip, hwnd);
    }
}

/// A toolbar's answer to its tooltip's TTN_GETDISPINFOW for button
/// `idFrom`: the parent's TBN_GETINFOTIP, else the parent's
/// TTN_GETDISPINFO, else a label TBSTYLE_EX_MIXEDBUTTONS hides in a
/// TBSTYLE_LIST toolbar.
fn toolbar_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, block: u64) -> u32 {
    let view = View::new_at(memory, &DISPINFO_W, block);
    let command = view.get32(memory, 1);
    let buttons = crate::win32::commctrl::tip_buttons(ctx, hwnd);
    let Some(button) = buttons.iter().find(|b| b.command == command && !b.separator) else { return 0 };
    let (parent, id) = crate::win32::commctrl::toolbar_notify_target(ctx, hwnd);
    if !exists(ctx, parent) {
        return 0;
    }
    // TBN_GETINFOTIPA/W(pszText, cchTextMax, iItem, lParam).
    let wide = crate::win32::controls::sends_wide(ctx, hwnd);
    let x64 = memory.ptr_size() == 8;
    let size = GETINFOTIP.size(x64);
    let capacity = INFOTIPSIZE as u32;
    let info = user::scratch(ctx, size + capacity * 2 + 2);
    if info != 0 {
        let _ = memory.write_bytes(info, &vec![0u8; (size + capacity * 2 + 2) as usize]);
        let text = info + size;
        let iv = View::new(memory, &GETINFOTIP, info);
        for (field, value) in [(0, hwnd), (1, id), (2, if wide { TBN_GETINFOTIPW } else { TBN_GETINFOTIPA }), (3, text), (4, capacity), (5, command)] {
            iv.set(memory, field, value);
        }
        // The button's dwData whole, and the text a 64-bit parent points
        // pszText at read where it is (#2082).
        iv.set_wide(memory, 6, button.data);
        user::send(ctx, memory, parent, WM_NOTIFY, id, info);
        let at = iv.get(memory, 3);
        let units = if at == 0 {
            Vec::new()
        } else if wide {
            unicode::read_wstr_at(memory, at)
        } else {
            unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, at))
        };
        user::free_scratch(ctx, info);
        // lpszText at the toolbar's own copy, szText left alone (#1296;
        // tb1296.c, run 50988969783: "other \"InfoW\"").
        if !units.is_empty() {
            set_dispinfo_block_at(ctx, memory, block, &units);
            return 0;
        }
    }
    let answer = forward_dispinfo_at(ctx, memory, hwnd, parent, block);
    // A label TBSTYLE_EX_MIXEDBUTTONS hides in a TBSTYLE_LIST toolbar,
    // where the parent left lpszText at an empty text; a toolbar without
    // TBSTYLE_LIST shows every label and gives none (#1211; tip1211.c,
    // run 50837291482, comctl32 versions 5 and 6, I_IMAGENONE buttons
    // too). lpszText then points at the toolbar's own copy.
    let raw = view.get(memory, DI_TEXT);
    let left_empty = raw >= 0x10000 && memory.read_bytes_at(raw, 2).is_some_and(|b| b == [0, 0]);
    let hidden = style_of(ctx, hwnd) & TBSTYLE_LIST != 0 && button.ex_style & TBSTYLE_EX_MIXEDBUTTONS != 0 && button.style & BTNS_SHOWTEXT == 0;
    if left_empty && hidden && !button.label.is_empty() {
        set_dispinfo_block_at(ctx, memory, block, &button.label);
    }
    answer
}

/// A toolbar button as its tooltip sees it.
#[derive(Clone, Debug, Default)]
pub struct TipButton {
    pub command: u32,
    pub separator: bool,
    pub rect: Rect,
    /// dwData, whole (#2082).
    pub data: u64,
    pub label: Vec<u16>,
    pub style: u8,
    pub ex_style: u32,
}


// ── A status bar's tooltip ──────────────────────────────────────────────
//
// As sb1267.c measured it (#1267; run 50888810708, comctl32 versions 5
// and 6, Windows Server 2022 and 2025, kept as testdata/sb1267*.txt).

/// What a status bar does about its tooltip (SBT_TOOLTIPS), before its
/// own procedure: made at the first mouse move over it, the mouse
/// relayed; its TTN_GETDISPINFO answered (whoever sends it);
/// SB_SETTIPTEXT and SB_GETTIPTEXT keep a part's tip (with or without
/// SBT_TOOLTIPS).
pub fn status_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    let tip = control_tip(ctx, hwnd).map_or(0, |c| c.tip);
    match msg {
        WM_MOUSEMOVE | 0x0201 | 0x0202 | 0x0204 | 0x0205 | 0x0207 | 0x0208 => {
            let tip = if tip == 0 && msg == WM_MOUSEMOVE && style_of(ctx, hwnd) & SBT_TOOLTIPS != 0 { create_status_tip(ctx, memory, hwnd) } else { tip };
            if tip != 0 {
                status_changed(ctx, hwnd);
                relay_to(ctx, memory, tip, hwnd, msg, lparam);
            }
            None
        }
        WM_NOTIFY => {
            let (w_whole, at) = crate::win32::x64::relayed_params(ctx, WM_NOTIFY, wparam, lparam);
            if at == 0 {
                return None;
            }
            let view = View::new_at(memory, &crate::win32::x64::NMHDR, at);
            let (from, code) = (view.get32(memory, 0), view.get32(memory, 2));
            match code {
                TTN_GETDISPINFOW => Some(status_dispinfo(ctx, memory, hwnd, at)),
                // Passed to the parent as it came, for any part.
                TTN_GETDISPINFOA => {
                    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
                    Some(if exists(ctx, parent) {
                        crate::win32::x64::with_whole(ctx, &[u64::from(WM_NOTIFY), w_whole, at], || {
                            user::send(ctx, memory, parent, WM_NOTIFY, wparam, lparam)
                        })
                    } else {
                        0
                    })
                }
                TTN_SHOW | TTN_POP if tip != 0 && from == tip => Some(0),
                _ => None,
            }
        }
        // SB_SETTIPTEXTA/W(part, text): kept for a part there is; NULL
        // takes the tip off.
        SB_SETTIPTEXTA | SB_SETTIPTEXTW => {
            let part = wparam & 0xFFFF;
            // (The text whole, as the program's SendMessage gives it: a
            // 64-bit program's may be above 4 GiB, its low half under
            // 0x10000, #2028.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if (part as usize) < status_part_count(ctx, hwnd) {
                if at == 0 {
                    with_control_tip(ctx, hwnd, |c| c.texts.remove(&part));
                } else {
                    let text = if at < 0x10000 {
                        Vec::new()
                    } else if msg == SB_SETTIPTEXTW {
                        unicode::read_wstr_at(memory, at)
                    } else {
                        unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, at))
                    };
                    with_control_tip(ctx, hwnd, |c| c.texts.insert(part, text));
                }
            }
            Some(0)
        }
        // SB_GETTIPTEXTA/W(MAKEWPARAM(part, size), buffer): 0; a part with
        // no tip leaves the buffer as it was. W's size is in bytes (4:
        // one character and the 0); A's is filled to the size with no 0
        // when the text does not fit.
        SB_GETTIPTEXTA | SB_GETTIPTEXTW => {
            let (part, size) = (wparam & 0xFFFF, (wparam >> 16) as usize);
            let text = control_tip(ctx, hwnd).and_then(|c| c.texts.get(&part).cloned());
            // (The buffer whole, #2028.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if let (Some(text), true) = (text, at != 0) {
                if msg == SB_GETTIPTEXTW {
                    if size >= 2 {
                        let n = text.len().min(size / 2 - 1);
                        unicode::write_wide_at(memory, at, &text[..n], true);
                    }
                } else {
                    let mut bytes = crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &text);
                    bytes.push(0);
                    bytes.truncate(size);
                    let _ = memory.write_bytes_at(at, &bytes);
                }
            }
            Some(0)
        }
        0x0002 => {
            drop_control_tip(ctx, memory, hwnd, tip);
            None
        }
        _ => None,
    }
}

/// A status bar's tooltip: TTS_ALWAYSTIP, no NM_TOOLTIPSCREATED.
fn create_status_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let params = user::CreateParams { class: "tooltips_class32".into(), style: WS_POPUP | TTS_ALWAYSTIP, parent: hwnd, wide: true, ..Default::default() };
    let tip = user::create_window(ctx, memory, params);
    if tip != 0 {
        with_control_tip(ctx, hwnd, |c| c.tip = tip);
    }
    tip
}

fn status_part_count(ctx: &ApiContext, hwnd: u32) -> usize {
    crate::win32::commctrl::status_tip_tools(ctx, hwnd).len() - 1
}

/// A status bar's parts changed (SB_SETPARTS, SB_SIMPLE, its size): the
/// tips of parts no longer there go, its tooltip's tools follow at once
/// (SB_SIMPLEID's first, then one per part, flags 0x40, callback).
pub fn status_changed(ctx: &ApiContext, hwnd: u32) {
    let count = status_part_count(ctx, hwnd) as u32;
    if control_tip(ctx, hwnd).is_none() {
        return;
    }
    with_control_tip(ctx, hwnd, |c| c.texts.retain(|&part, _| part < count));
    let tip = control_tip(ctx, hwnd).map_or(0, |c| c.tip);
    if tip != 0 {
        let wanted = crate::win32::commctrl::status_tip_tools(ctx, hwnd);
        sync_tools(ctx, tip, hwnd, &wanted, TTF_UNICODE, false, true);
    }
}

/// Whether a status bar's part `id` has a tip to show: its text was cut
/// off when last set or drawn, or it has an icon and no text (a text that
/// fits with an icon: no), simple mode or not (a part cut off still asks
/// while simple); SB_SIMPLEID only while simple, its text cut off.
fn status_shows_tip(ctx: &ApiContext, hwnd: u32, id: u32) -> bool {
    use crate::win32::commctrl::{status_has_icon, status_is_simple, status_part_text, status_text_cut};
    if id == 255 {
        return status_is_simple(ctx, hwnd) && status_text_cut(ctx, hwnd, 255);
    }
    if id as usize >= status_part_count(ctx, hwnd) {
        return false;
    }
    let text = status_part_text(ctx, hwnd, id);
    if text.iter().all(|&u| u == u16::from(b'\t')) {
        return status_has_icon(ctx, hwnd, id);
    }
    status_text_cut(ctx, hwnd, id)
}

/// A status bar's answer to TTN_GETDISPINFOW for part `idFrom`: nothing
/// (the parent not asked) unless the part has a tip to show; then the
/// parent's TTN_GETDISPINFOW (no A after it), and if lpszText still
/// points at an empty szText, the bar's copy of the part's tip, or NULL
/// when SB_SETTIPTEXT gave none.
fn status_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, block: u64) -> u32 {
    let view = View::new_at(memory, &DISPINFO_W, block);
    let part = view.get32(memory, 1);
    if !status_shows_tip(ctx, hwnd, part) {
        return 0;
    }
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    let answer = if exists(ctx, parent) { forward_dispinfo_at(ctx, memory, hwnd, parent, block) } else { 0 };
    let sz = view.at_whole(DI_SZTEXT);
    let untouched = view.get(memory, DI_TEXT) == sz && memory.read_bytes_at(sz, 2).is_none_or(|b| b == [0, 0]);
    if untouched {
        match control_tip(ctx, hwnd).and_then(|c| c.texts.get(&part).cloned()) {
            Some(tip) => set_dispinfo_block_at(ctx, memory, block, &tip),
            None => view.set_wide(memory, DI_TEXT, 0),
        }
    }
    answer
}
