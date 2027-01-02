//! A task dialog's window and controls made from its layout, and made again when it changes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A button's label as it is measured: without its mnemonic's mark.
pub(super) fn label_shown(label: &[u16]) -> Vec<u16> {
    let amp = u16::from(b'&');
    let mut out = Vec::with_capacity(label.len());
    let mut units = label.iter();
    while let Some(&unit) = units.next() {
        if unit == amp {
            out.extend(units.next());
        } else {
            out.push(unit);
        }
    }
    out
}

/// The system icon TD_*_ICON names (IDI_*), if `icon` is one.
fn stock_icon(icon: u32) -> Option<u32> {
    match icon {
        0xFFFF => Some(32515), // TD_WARNING_ICON: IDI_EXCLAMATION
        0xFFFE => Some(32513), // TD_ERROR_ICON: IDI_HAND
        0xFFFD => Some(32516), // TD_INFORMATION_ICON: IDI_ASTERISK
        0xFFFC => Some(32518), // TD_SHIELD_ICON: IDI_SHIELD
        _ => None,
    }
}

/// Where a dialog `size` big goes (#907; `taskdlg.c`, run 50480684908):
/// in the middle of the work area, or of `over` (the owner's window,
/// TDF_POSITION_RELATIVE_TO_WINDOW), then up and left by its frame's
/// left and top (`frame`: Windows centres the window's size and takes
/// the place it finds for the client area's: a 366 x 141 dialog on a
/// 1024 x 720 work area is at 321, 258, its frame 8 and 31), and not
/// left of or above the work area.
pub fn place(work: Rect, over: Option<Rect>, size: (i32, i32), frame: (i32, i32)) -> (i32, i32) {
    let area = over.unwrap_or(work);
    let x = area.left + (area.width() - size.0) / 2 - frame.0;
    let y = area.top + (area.height() - size.1) / 2 - frame.1;
    (x.max(work.left), y.max(work.top))
}

/// The icon `value` names, as pszMainIcon and pszFooterIcon do: an icon
/// handle (`handle`: TDF_USE_HICON_*), a TD_*_ICON, or a resource of
/// the program's (its name whole: a 64-bit program's may be above 4 GiB,
/// #2170); 0 without one.
pub(super) fn icon_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, config: &Config, value: u64, handle: bool) -> u32 {
    if handle {
        // (An HICON: OTW's handle.)
        value as u32
    } else if let Some(id) = u32::try_from(value).ok().and_then(stock_icon) {
        user::load_icon(ctx, memory, 0, id)
    } else if value != 0 && config.instance != 0 {
        user::load_icon_at(ctx, memory, config.instance, value)
    } else {
        0
    }
}

/// The dialog's styles for a configuration (`taskdlg.c`: 96C00284 and
/// 00010101 shown): DS_SETFOREGROUND | DS_MODALFRAME | DS_3DLOOK,
/// WS_EX_CONTROLPARENT | WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME; a close
/// box only where closing cancels, or with the minimize box of
/// TDF_CAN_BE_MINIMIZED (96CA0284); TDF_RTL_LAYOUT is WS_EX_LAYOUTRTL
/// (00410101).
pub fn styles(config: &Config) -> (u32, u32) {
    let minimize = config.flags & TDF_CAN_BE_MINIMIZED != 0;
    let style = user::WS_POPUP
        | user::WS_CAPTION
        | user::WS_CLIPSIBLINGS
        | user::WS_CLIPCHILDREN
        | 0x284
        | if config.cancellable() || minimize { user::WS_SYSMENU } else { 0 }
        | if minimize { user::WS_MINIMIZEBOX } else { 0 };
    let ex_style = user::WS_EX_DLGMODALFRAME | 0x0001_0100 | if config.flags & TDF_RTL_LAYOUT != 0 { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
    (style, ex_style)
}

/// The dialog's title: the program's name without one.
pub(super) fn title_of(ctx: &ApiContext, config: &Config) -> Vec<u16> {
    if config.title.is_empty() {
        let path = ctx.shared.borrow().program_path.clone();
        let name = path.rsplit(|&c| c == b'\\').next().unwrap_or(&path).to_vec();
        unicode::ansi_to_wide(&name)
    } else {
        config.title.clone()
    }
}

/// Where the dialog's parts go now, and its texts wrapped as they were
/// measured (a static breaks lines at line feeds): content, expanded
/// information, footer, main instruction.
pub(super) fn plan_of(ctx: &ApiContext, task: &Task) -> (Layout, [Vec<u16>; 4]) {
    let shown_config = as_shown(&task.config);
    let (config, shell, big) = (&shown_config, controls::shell_dialog_font(ctx), task.font);
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(crate::win32::gdi::DcTarget::Memory);
    let font = |main: bool| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = if main { big } else { shell };
        }
    };
    let measure = |text: &[u16], main: bool, room: i32| -> (i32, i32) {
        font(main);
        let extent = |units: &[u16]| controls::label_extent(ctx, hdc, units);
        let wrapped = controls::wrap_text(|units| extent(units).0, text, room);
        let lines: Vec<&[u16]> = wrapped.split(|&u| u == u16::from(b'\n')).collect();
        (lines.iter().map(|l| extent(l).0).max().unwrap_or(0), extent(&[u16::from(b'X')]).1.max(1) * lines.len() as i32)
    };
    let shown = Shown { icon: task.icons.0 != 0, footer_icon: task.icons.1 != 0, open: task.open };
    // (No higher than the work area: #991.)
    let tallest = {
        let (style, ex_style) = styles(config);
        let (_, t, _, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, ex_style, false);
        user::work_area(&ctx.shared.borrow().gui).height() - t - b
    };
    let plan = layout_within(config, shown, &measure, tallest);
    let wrap = |text: &[u16], main: bool, rect: Option<Rect>| -> Vec<u16> {
        font(main);
        controls::wrap_text(|units| controls::label_extent(ctx, hdc, units).0, text, rect.map_or(i32::MAX, |r| r.width()))
    };
    let texts = [wrap(&config.content, false, plan.content), wrap(&config.expanded, false, plan.expanded), wrap(&config.footer, false, plan.footer), wrap(&config.main, true, plan.main)];
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    (plan, texts)
}

/// Make the controls of the dialog's page as its `Task` says (its
/// configuration, whether it is expanded, what is chosen and turned off,
/// its progress bar's state), the dialog as big as they need and where
/// it is.
pub(super) fn build(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let Some(mut task) = with_task(ctx, dialog, |t| t.clone()) else { return };
    let (plan, texts) = plan_of(ctx, &task);
    let config = &task.config;
    let (style, ex_style) = ctx.shared.borrow().gui.window(dialog).map_or((0, 0), |w| (w.style, w.ex_style));
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, ex_style, false);
    // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, dialog, 0, 0, 0, plan.client.0 + l + r, plan.client.1 + t + b, 0x2 | 0x4 | 0x10);
    let named = |units: &[u16]| (unicode::ansi_per_unit(units), Some(units.to_vec()));
    // Scrolled (#991): the whole client area by `lift`, or the content
    // in its panel by `pos`.
    let pos = plan.scroll.map_or(0, |s| task.scroll.clamp(0, (s.total - s.page).max(0)));
    let lift = if plan.scroll.is_some_and(|s| !s.content) { pos } else { 0 };
    let child_at = |memory: &mut dyn GuestMemory, class: &str, label: &[u16], style: u32, rect: Rect, id: u32| -> u32 {
        user::create_window(
            ctx,
            memory,
            user::CreateParams {
                class: class.into(),
                title: named(label).0,
                title_wide: named(label).1,
                wide: true,
                style: user::WS_CHILD | user::WS_VISIBLE | style,
                x: rect.left,
                y: rect.top,
                width: rect.width(),
                height: rect.height(),
                parent: dialog,
                menu: id,
                ..user::CreateParams::default()
            },
        )
    };
    let child = |memory: &mut dyn GuestMemory, class: &str, label: &[u16], style: u32, rect: Rect, id: u32| -> u32 { child_at(memory, class, label, style, rect.offset(0, -lift), id) };
    // SS_ICON; the footer's stretched into its 16 pixels
    // (SS_REALSIZECONTROL).
    for (rect, icon, style) in [(plan.icon, task.icons.0, 0x3), (plan.footer_icon, task.icons.1, 0x43)] {
        if let Some(rect) = rect {
            let control = child(memory, "Static", &[], style, rect, 20);
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
                window.control.check = icon;
            }
        }
    }
    // SS_NOPREFIX: the texts are shown as they are; with
    // TDF_ENABLE_HYPERLINKS the content, expanded information and footer
    // are SysLinks of their markup, LWS_TRANSPARENT (#960; `taskdlg.c`
    // round 959, run 50496667160, dialog 900: 50000001).
    //
    // Tab goes through a SysLink's links (#991; `taskdlg.c` round 991,
    // run 50505114731, dialog 9911: from OK, Cancel, the footer's link,
    // the content's three, OK again): they are tab stops, and the
    // footer's comes after the buttons (`make_element`).
    let hyperlinks = config.flags & TDF_ENABLE_HYPERLINKS != 0;
    let mut elements = [0u32; 4];
    let make_element = |memory: &mut dyn GuestMemory, index: usize| -> u32 {
        let Some(mut rect) = [plan.content, plan.expanded, plan.footer, plan.main][index] else { return 0 };
        let mut text = texts[index].clone();
        // Content (and expanded information) that scrolls in its panel
        // (#991, #1010): drawn `pos` higher, what is outside the panel
        // cut. A Static's lines above the panel are gone (and the line it
        // cuts above it shown whole); a SysLink is drawn from above its
        // window's top.
        let mut link_scroll = 0;
        if let Some(scroll) = plan.scroll.filter(|s| s.content && index < 2) {
            let (top, bottom) = (scroll.bar.top, scroll.bar.bottom);
            let moved = rect.offset(0, -pos);
            let above = (top - moved.top).max(0);
            if hyperlinks {
                link_scroll = above;
                rect = Rect::new(rect.left, moved.top + above, rect.right, moved.bottom.min(bottom));
            } else {
                let lines = text.split(|&u| u == u16::from(b'\n')).count().max(1) as i32;
                let line = (rect.height() / lines).max(1);
                let (skip, cut) = (above / line, above % line);
                if skip > 0 {
                    text = text.split(|&u| u == u16::from(b'\n')).skip(skip as usize).collect::<Vec<_>>().join(&u16::from(b'\n'));
                }
                rect = Rect::new(rect.left, moved.top + above - cut, rect.right, moved.bottom.min(bottom));
            }
            if rect.bottom <= top.max(rect.top) {
                // (All of it outside the panel: nothing high.)
                rect = Rect::new(rect.left, top, rect.right, top);
            }
        }
        if hyperlinks && index < 3 {
            let markup = [&config.content, &config.expanded, &config.footer][index];
            let link = child(memory, "SysLink", markup, crate::win32::syslink::LWS_TRANSPARENT | WS_TABSTOP | WS_GROUP, rect, 0xFFFF);
            if link_scroll != 0 {
                crate::win32::syslink::scroll_to(ctx, link, link_scroll);
            }
            link
        } else {
            child(memory, "Static", &text, 0x80 | WS_GROUP, rect, 0xFFFF)
        }
    };
    let expand_below = config.flags & TDF_EXPAND_FOOTER_AREA != 0;
    elements[3] = make_element(memory, 3);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(elements[3]) {
        window.font = task.font;
    }
    elements[0] = make_element(memory, 0);
    if !expand_below {
        elements[1] = make_element(memory, 1);
    }
    // The scroll bar of a dialog too high for the work area (SBS_VERT),
    // the one it had kept while it scrolls (before the button groups so it
    // never joins the last one).
    let mut scroll_bar = task.scroll_bar;
    match plan.scroll {
        Some(scroll) => {
            if !ctx.shared.borrow().gui.window(scroll_bar).is_some_and(|w| w.parent == dialog) {
                scroll_bar = child_at(memory, "ScrollBar", &[], 0x1, scroll.bar, 0);
            } else {
                // SWP_NOZORDER | SWP_NOACTIVATE.
                user::set_window_pos(ctx, memory, scroll_bar, 0, scroll.bar.left, scroll.bar.top, scroll.bar.width(), scroll.bar.height(), 0x4 | 0x10);
            }
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(scroll_bar) {
                window.scroll[0] = (0, scroll.total - 1, pos, scroll.page as u32);
            }
        }
        None => {
            if scroll_bar != 0 {
                user::destroy_window(ctx, memory, scroll_bar);
            }
            scroll_bar = 0;
        }
    }
    task.scroll = pos;
    task.scroll_bar = scroll_bar;
    // PBS_MARQUEE while it is one.
    let bar = plan.progress.map_or(0, |rect| child(memory, "msctls_progress32", &[], if task.progress.marquee { 0x8 } else { 0 }, rect, 0));
    // Controls in Windows' Tab order (`entkey3022.c`, #3026): radio
    // buttons, command links, expander, verification box, the row's
    // buttons, then the footer's links.
    let mut radios = Vec::new();
    for (index, ((id, label), rect)) in config.radios.iter().zip(&plan.radios).enumerate() {
        // BS_AUTORADIOBUTTON | BS_MULTILINE | BS_TOP (Windows' 2409),
        // the first of its group.
        let control = child(memory, "Button", label, 0x2409 | WS_TABSTOP | if index == 0 { WS_GROUP } else { 0 }, *rect, RADIO_FIRST + index as u32);
        radios.push((*id, control));
    }
    let default = config.default_button();
    let mut buttons = Vec::new();
    // The command links: BS_COMMANDLINK | BS_MULTILINE, BS_DEFCOMMANDLINK
    // for the default one (Windows' 200E and 200F).
    // The title is the label, the note BCM_SETNOTE's (#959).
    for (index, ((id, label), rect)) in config.buttons.iter().zip(&plan.links).enumerate() {
        let (title, note) = link_parts(label);
        let control = child(memory, "Button", &title, 0x200E | WS_TABSTOP | u32::from(*id == default) | if index == 0 { WS_GROUP } else { 0 }, *rect, *id);
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
            window.control.button.note = note;
            window.control.button.no_glyph = config.links_without_glyph();
        }
        buttons.push((*id, control));
    }
    let (collapsed, expanded) = config.expander_labels();
    let expander = plan.expander.map_or(0, |rect| child(memory, "Button", if task.open { &expanded } else { &collapsed }, WS_TABSTOP | WS_GROUP, rect, EXPANDER));
    // BS_AUTOCHECKBOX.
    let verification = plan.verification.map_or(0, |rect| child(memory, "Button", &config.verification, 0x3 | WS_TABSTOP | WS_GROUP, rect, VERIFICATION));
    for (index, ((id, label), rect)) in config.row_buttons().iter().zip(&plan.buttons).enumerate() {
        // BS_DEFPUSHBUTTON for the default one.
        let control = child(memory, "Button", label, WS_TABSTOP | u32::from(*id == default) | if index == 0 { WS_GROUP } else { 0 }, *rect, *id);
        buttons.push((*id, control));
    }
    elements[2] = make_element(memory, 2);
    if expand_below {
        elements[1] = make_element(memory, 1);
    }
    for &(id, control) in &radios {
        set_check(ctx, control, id == task.radio);
    }
    set_check(ctx, verification, task.verified);
    for &id in &task.shields {
        if let Some(&(_, control)) = buttons.iter().find(|c| c.0 == id) {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
                window.control.button.shield = true;
            }
        }
    }
    for &(radio, id) in &task.disabled {
        let list = if radio { &radios } else { &buttons };
        if let Some(&(_, control)) = list.iter().find(|c| c.0 == id) {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
                window.disabled = true;
            }
        }
    }
    if bar != 0 {
        // PBM_SETRANGE32, PBM_SETPOS.
        user::send(ctx, memory, bar, 0x406, task.progress.low as u32, task.progress.high as u32);
        user::send(ctx, memory, bar, 0x402, task.progress.pos as u32, 0);
    }
    (task.buttons, task.radios, task.verification, task.expander, task.bar, task.elements, task.plan) = (buttons, radios, verification, expander, bar, elements, plan);
    with_task(ctx, dialog, |t| *t = task);
    controls::use_shell_font(ctx, dialog);
}

/// What of the dialog a window is, to find it again once the dialog's
/// controls have been made anew.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Part {
    Button(u32),
    Radio(u32),
    Verification,
    Expander,
}

impl Task {
    fn part_of(&self, hwnd: u32) -> Option<Part> {
        if hwnd == 0 {
            None
        } else if hwnd == self.verification {
            Some(Part::Verification)
        } else if hwnd == self.expander {
            Some(Part::Expander)
        } else if let Some(button) = self.buttons.iter().find(|b| b.1 == hwnd) {
            Some(Part::Button(button.0))
        } else {
            self.radios.iter().find(|r| r.1 == hwnd).map(|r| Part::Radio(r.0))
        }
    }

    pub(super) fn window_of(&self, part: Part) -> u32 {
        match part {
            Part::Verification => self.verification,
            Part::Expander => self.expander,
            Part::Button(id) => self.buttons.iter().find(|b| b.0 == id).map_or(0, |b| b.1),
            Part::Radio(id) => self.radios.iter().find(|r| r.0 == id).map_or(0, |r| r.1),
        }
    }
}

/// The dialog's controls but `kept` gone. The focus goes from one to the
/// next as they go: a radio button it passes is not chosen by that
/// (#2717).
pub(super) fn destroy_controls(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, kept: u32) {
    let mut old = user::children(&ctx.shared.borrow().gui, dialog);
    old.retain(|&control| control != kept);
    for &control in &old {
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(control) {
            window.control.button.dont_click = true;
        }
    }
    for control in old {
        user::destroy_window(ctx, memory, control);
    }
}

/// The dialog's controls made anew where they go now, the dialog's top
/// left where it was (as Windows keeps it when its expander is pressed,
/// an element's text is set or its page changes), and the focus on what
/// had it.
pub(super) fn rebuild(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    let part = with_task(ctx, dialog, |t| t.part_of(focus)).flatten();
    let bar = with_task(ctx, dialog, |t| t.scroll_bar).unwrap_or(0);
    destroy_controls(ctx, memory, dialog, bar);
    build(ctx, memory, dialog);
    let again = part.and_then(|part| with_task(ctx, dialog, |t| t.window_of(part))).unwrap_or(0);
    if again != 0 {
        user::set_focus(ctx, memory, again);
    }
}
