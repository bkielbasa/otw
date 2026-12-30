//! A task dialog shown: opened, navigated, its timer, its procedure's messages and what it returns.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// TDF_CALLBACK_TIMER's timer of the dialog, started or taken away, and
/// its count from now.
fn set_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32) {
    let wanted = with_task(ctx, dialog, |t| t.config.flags & TDF_CALLBACK_TIMER != 0).unwrap_or(false);
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    let now = shared.ticks();
    shared.gui.timers.retain(|t| !(t.hwnd == dialog && t.id == TIMER));
    if wanted {
        shared.gui.timers.push(crate::win32::GuestTimer { hwnd: dialog, thread, id: TIMER, interval: TIMER_MS, proc_va: 0, due: now + u64::from(TIMER_MS) });
    }
    if let Some(task) = shared.gui.ext.get_mut::<TaskDialogs>().0.get_mut(&dialog) {
        task.started = now;
    }
}

/// A task for a configuration as its dialog opens (or its page is
/// shown): nothing chosen yet.
fn task_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, config: Config, font: u32) -> Task {
    let icons = (
        icon_of(ctx, memory, &config, config.icon, config.flags & TDF_USE_HICON_MAIN != 0),
        // (No footer, no icon of it.)
        if config.footer.is_empty() { 0 } else { icon_of(ctx, memory, &config, config.footer_icon, config.flags & TDF_USE_HICON_FOOTER != 0) },
    );
    Task {
        open: config.flags & TDF_EXPANDED_BY_DEFAULT != 0,
        verified: config.flags & TDF_VERIFICATION_FLAG_CHECKED != 0,
        progress: Progress { marquee: config.bar() == Some(true), ..Progress::default() },
        icons,
        font,
        config,
        ..Task::default()
    }
}

/// Make the dialog's windows (not shown yet) and tell its callback it is
/// there; its window, 0 if it could not be made.
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, config: Config) -> u32 {
    let big = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(crate::win32::gdi::LogFont {
        height: -16,
        width: 0,
        escapement: 0,
        weight: 400,
        italic: false,
        underline: false,
        strike: false,
        charset: 1,
        pitch: 0,
        quality: 0,
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        face: b"MS Shell Dlg 2".to_vec(),
    }));
    let (style, ex_style) = styles(&config);
    let owner_top = {
        let shared = ctx.shared.borrow();
        if config.owner != 0 { shared.gui.top_level_for(config.owner).unwrap_or(config.owner) } else { 0 }
    };
    let title = title_of(ctx, &config);
    let named = |units: &[u16]| (unicode::ansi_per_unit(units), Some(units.to_vec()));
    // (Its size and its place once its parts are known.)
    let dialog = user::create_window(
        ctx,
        memory,
        user::CreateParams {
            ex_style,
            class: "#32770".into(),
            title: named(&title).0,
            title_wide: named(&title).1,
            wide: true,
            style,
            x: 0,
            y: 0,
            width: CLIENT_WIDTH,
            height: 100,
            parent: owner_top,
            ..user::CreateParams::default()
        },
    );
    if dialog == 0 {
        ctx.shared.borrow_mut().gdi.objects.remove(&big);
        return 0;
    }
    {
        // A dialog whose procedure is OTW's (as `create_dialog_from`
        // makes one): DWLP_MSGRESULT, DWLP_DLGPROC, DWLP_USER.
        let proc_va = ctx.builtin_proc("OTW_TaskDialogProc");
        let mut shared = ctx.shared.borrow_mut();
        let x64 = shared.x64;
        if let Some(window) = shared.gui.window_mut(dialog) {
            window.dlg_proc = proc_va;
            let size = if x64 { 48 } else { 12 };
            if window.extra.len() < size {
                window.extra.resize(size, 0);
            }
            if !x64 {
                window.extra[4..8].copy_from_slice(&proc_va.to_le_bytes());
            }
        }
    }
    let first_radio = config.first_radio();
    let over = (config.flags & TDF_POSITION_RELATIVE_TO_WINDOW != 0 && config.owner != 0).then(|| user::window_screen_rect(&ctx.shared.borrow().gui, config.owner));
    let task = task_for(ctx, memory, config, big);
    ctx.shared.borrow_mut().gui.ext.get_mut::<TaskDialogs>().0.insert(dialog, task);
    build(ctx, memory, dialog);
    let (w, h) = ctx.shared.borrow().gui.window(dialog).map_or((0, 0), |w| (w.width, w.height));
    let (l, t, _, _) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, ex_style, false);
    let (x, y) = place(user::work_area(&ctx.shared.borrow().gui), over, (w, h), (l, t));
    // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, dialog, 0, x, y, 0, 0, 0x1 | 0x4 | 0x10);
    set_timer(ctx, memory, dialog);
    tell(ctx, memory, dialog, TDN_DIALOG_CONSTRUCTED, 0);
    tell(ctx, memory, dialog, TDN_CREATED, 0);
    if first_radio != 0 {
        choose_radio(ctx, dialog, first_radio);
        tell(ctx, memory, dialog, TDN_RADIO_BUTTON_CLICKED, first_radio);
    }
    dialog
}

/// TDM_NAVIGATE_PAGE: the dialog shows another configuration's page, its
/// top left where it was; its callback hears TDN_DIALOG_CONSTRUCTED now
/// and TDN_NAVIGATED once the message has been answered (`taskdlg.c`:
/// "7(0) 0(0) 6(200) 7(0)" as the message answers, then "1(0)"; no
/// TDN_CREATED and no TDN_DESTROYED).
pub(super) fn navigate(ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, config: Config) {
    let Some(font) = with_task(ctx, dialog, |t| t.font) else { return };
    let (style, ex_style) = styles(&config);
    let title = String::from_utf16_lossy(&title_of(ctx, &config));
    build::destroy_controls(ctx, memory, dialog, 0);
    let task = task_for(ctx, memory, config, font);
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(window) = shared.gui.window_mut(dialog) {
            (window.style, window.ex_style) = (style | (window.style & user::WS_VISIBLE), ex_style);
            crate::win32::kobj::with(|k| k.set_top_level_title(dialog, &title));
            window.title = title;
            window.nc_dirty = true;
        }
        shared.gui.ext.get_mut::<TaskDialogs>().0.insert(dialog, task);
    }
    build(ctx, memory, dialog);
    set_timer(ctx, memory, dialog);
    tell(ctx, memory, dialog, TDN_DIALOG_CONSTRUCTED, 0);
    let (default, radio) = with_task(ctx, dialog, |t| (t.config.default_button(), t.config.first_radio())).unwrap_or((0, 0));
    choose_radio(ctx, dialog, radio);
    let focus = with_task(ctx, dialog, |t| t.window_of(Part::Button(default))).unwrap_or(0);
    if focus != 0 {
        user::set_focus(ctx, memory, focus);
    }
    user::post(ctx, dialog, NAVIGATED, 0, 0);
}

pub(super) fn set_check(ctx: &ApiContext, control: u32, checked: bool) {
    let mut shared = ctx.shared.borrow_mut();
    if let Some(window) = shared.gui.window_mut(control) {
        window.control.check = (window.control.check & !3) | u32::from(checked);
    }
    user::invalidate(&mut shared.gui, control, None, true, false);
}

pub(super) fn is_checked(ctx: &ApiContext, control: u32) -> bool {
    ctx.shared.borrow().gui.window(control).is_some_and(|w| w.control.check & 3 == 1)
}

/// Radio button `id` chosen: it alone is marked. False without it.
fn choose_radio(ctx: &ApiContext, hwnd: u32, id: u32) -> bool {
    let Some(radios) = with_task(ctx, hwnd, |t| t.radios.clone()).filter(|r| r.iter().any(|r| r.0 == id)) else { return false };
    for (radio, control) in radios {
        set_check(ctx, control, radio == id);
    }
    with_task(ctx, hwnd, |t| t.radio = id);
    true
}

/// A button pressed (or TDM_CLICK_BUTTON): the callback may keep the
/// dialog open (S_FALSE); else it ends with `id`.
fn click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, id: u32) {
    if tell(ctx, memory, hwnd, TDN_BUTTON_CLICKED, id) == 1 {
        return;
    }
    controls::end_dialog_with(ctx, hwnd, id);
}

/// The expander pressed: the expanded information shown or hidden, the
/// dialog as big as it now needs; the callback hears
/// TDN_EXPANDO_BUTTON_CLICKED with whether it is shown.
fn expand(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(open) = with_task(ctx, hwnd, |t| {
        t.open = !t.open;
        t.open
    }) else {
        return;
    };
    rebuild(ctx, memory, hwnd);
    tell(ctx, memory, hwnd, TDN_EXPANDO_BUTTON_CLICKED, u32::from(open));
}

/// The progress bar's messages (`taskdlg.c`, dialogs 19 and 20): what
/// each answers.
pub(super) fn progress(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, task: &Task, msg: u32, wparam: u32, lparam: u32) -> u32 {
    if task.bar == 0 {
        return 0;
    }
    let (bar, mut now) = (task.bar, task.progress);
    let answer = match msg {
        // The range before, MAKELPARAM(low, high); the position stays
        // in the new one.
        TDM_SET_PROGRESS_BAR_RANGE => {
            let before = (now.low as u32 & 0xFFFF) | (now.high as u32 & 0xFFFF) << 16;
            (now.low, now.high) = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32);
            now.pos = now.pos.clamp(now.low, now.high.max(now.low));
            user::send(ctx, memory, bar, 0x406, now.low as u32, now.high as u32);
            user::send(ctx, memory, bar, 0x402, now.pos as u32, 0);
            before
        }
        // The position before; a marquee's stays.
        TDM_SET_PROGRESS_BAR_POS => {
            let before = now.pos as u32;
            if !now.marquee {
                now.pos = (wparam as i32).clamp(now.low, now.high.max(now.low));
                user::send(ctx, memory, bar, 0x402, now.pos as u32, 0);
            }
            before
        }
        // The state before.
        TDM_SET_PROGRESS_BAR_STATE => {
            let before = now.state;
            now.state = wparam;
            user::send(ctx, memory, bar, 0x410, wparam, 0);
            before
        }
        // PBS_MARQUEE on or off; one turned on starts at the range's
        // low end.
        TDM_SET_MARQUEE_PROGRESS_BAR => {
            now.marquee = wparam != 0;
            if now.marquee {
                now.pos = now.low;
                user::send(ctx, memory, bar, 0x402, now.pos as u32, 0);
            }
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(bar) {
                window.style = (window.style & !0x8) | if now.marquee { 0x8 } else { 0 };
            }
            user::invalidate(&mut shared.gui, bar, None, true, false);
            0
        }
        // PBM_SETMARQUEE.
        _ => {
            user::send(ctx, memory, bar, 0x40A, wparam, lparam);
            1
        }
    };
    with_task(ctx, hwnd, |t| t.progress = now);
    answer
}

/// The task dialog's dialog procedure.
pub fn task_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let Some(task) = with_task(ctx, hwnd, |t| t.clone()) else { return 0 };
    // What a message of the dialog's own answers (DWLP_MSGRESULT).
    let answer = |value: u32| -> u32 {
        controls::set_msg_result(ctx, hwnd, value);
        1
    };
    match msg {
        WM_COMMAND if wparam >> 16 == 0 => {
            let id = wparam & 0xFFFF;
            if let Some(&(radio, _)) = id.checked_sub(RADIO_FIRST).and_then(|i| task.radios.get(i as usize)) {
                choose_radio(ctx, hwnd, radio);
                tell(ctx, memory, hwnd, TDN_RADIO_BUTTON_CLICKED, radio);
            } else if id == VERIFICATION && task.verification != 0 {
                let checked = is_checked(ctx, task.verification);
                with_task(ctx, hwnd, |t| t.verified = checked);
                tell(ctx, memory, hwnd, TDN_VERIFICATION_CLICKED, u32::from(checked));
            } else if id == EXPANDER && task.expander != 0 {
                expand(ctx, memory, hwnd);
            } else if task.buttons.iter().any(|b| b.0 == id) || id == IDCANCEL && task.config.cancellable() {
                click(ctx, memory, hwnd, id);
            }
            1
        }
        // The scroll bar of a dialog too high for the work area (#991):
        // the dialog made again scrolled (on letting go of the thumb).
        WM_VSCROLL if lparam != 0 && lparam == task.scroll_bar => {
            if let Some(scroll) = task.plan.scroll {
                let code = wparam & 0xFFFF;
                let to = scrolled(task.scroll, code, (wparam >> 16) as i32, scroll.total, scroll.page);
                if to != task.scroll && code != SB_THUMBTRACK {
                    with_task(ctx, hwnd, |t| t.scroll = to);
                    rebuild(ctx, memory, hwnd);
                }
            }
            1
        }
        // A hyperlink clicked (NM_CLICK) or entered (NM_RETURN) in the
        // content, expanded information or footer: TDN_HYPERLINK_CLICKED
        // with its href ("" without one; #960, `taskdlg.c` round 959, run
        // 50496667160, dialog 900: "one", "two", "", "foot").
        WM_NOTIFY if crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1 != 0 => {
            // (The NMLINK whole: its link's, OTW's, or one a 64-bit
            // program sends above 4 GiB, Round 20 of #2028.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            let ptr = u64::from(memory.ptr_size());
            let from = memory.read_u32_at(at).unwrap_or(0);
            let code = memory.read_u32_at(at + 2 * ptr).unwrap_or(0);
            if (code == crate::win32::syslink::NM_CLICK || code == crate::win32::syslink::NM_RETURN) && from != 0 && task.elements[..3].contains(&from) {
                let header = if ptr == 8 { 24 } else { 12 };
                let item = memory.read_u32_at(at + header + 4).unwrap_or(0) as usize;
                let url = crate::win32::syslink::url_of(ctx, from, item).unwrap_or_default();
                let at = user::scratch(ctx, 2 * url.len() as u32 + 2);
                unicode::write_wide(memory, at, &url, true);
                tell_with(ctx, memory, hwnd, TDN_HYPERLINK_CLICKED, 0, at);
                user::free_scratch(ctx, at);
            }
            0
        }
        // Its title bar's close (Escape is IDCANCEL's WM_COMMAND).
        WM_CLOSE => {
            if task.config.cancellable() {
                click(ctx, memory, hwnd, IDCANCEL);
            }
            1
        }
        // TDF_CALLBACK_TIMER: the callback hears how long the dialog has
        // been there, in milliseconds, about every 200 of them
        // (`taskdlg.c`: 250, 407, 610, 813, 1016); S_FALSE starts the
        // count again (then 203, 406).
        WM_TIMER if u64::from(wparam) == TIMER && task.config.flags & TDF_CALLBACK_TIMER != 0 => {
            let now = ctx.shared.borrow().ticks();
            if tell(ctx, memory, hwnd, TDN_TIMER, now.wrapping_sub(task.started) as u32) == 1 {
                let now = ctx.shared.borrow().ticks();
                with_task(ctx, hwnd, |t| t.started = now);
            }
            1
        }
        // F1.
        WM_HELP => {
            tell(ctx, memory, hwnd, TDN_HELP, 0);
            answer(0)
        }
        NAVIGATED => {
            // (Not the default radio button's TDN_RADIO_BUTTON_CLICKED,
            // as a dialog that opens tells after TDN_CREATED: #961;
            // `taskdlg.c` round 959, run 50496667160, dialog 901: 7, 1,
            // the radio button chosen all the same.)
            tell(ctx, memory, hwnd, TDN_NAVIGATED, 0);
            1
        }
        TDM_NAVIGATE_PAGE => {
            // (The TASKDIALOGCONFIG whole as the program sent it, #2170.)
            let lparam = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if let Some(config) = read_config_at(ctx, memory, lparam) {
                navigate(ctx, memory, hwnd, config);
            }
            answer(0)
        }
        // (A button turned off is clicked all the same.)
        TDM_CLICK_BUTTON => {
            click(ctx, memory, hwnd, wparam);
            answer(0)
        }
        // (Windows tells of it twice.)
        TDM_CLICK_RADIO_BUTTON => {
            if choose_radio(ctx, hwnd, wparam) {
                tell(ctx, memory, hwnd, TDN_RADIO_BUTTON_CLICKED, wparam);
                tell(ctx, memory, hwnd, TDN_RADIO_BUTTON_CLICKED, wparam);
            }
            answer(0)
        }
        TDM_CLICK_VERIFICATION => {
            if task.verification != 0 {
                set_check(ctx, task.verification, wparam != 0);
                with_task(ctx, hwnd, |t| t.verified = wparam != 0);
                if lparam != 0 {
                    user::set_focus(ctx, memory, task.verification);
                }
                tell(ctx, memory, hwnd, TDN_VERIFICATION_CLICKED, u32::from(wparam != 0));
            }
            answer(0)
        }
        TDM_ENABLE_BUTTON | TDM_ENABLE_RADIO_BUTTON => {
            let radio = msg == TDM_ENABLE_RADIO_BUTTON;
            let list = if radio { &task.radios } else { &task.buttons };
            if let Some(&(_, control)) = list.iter().find(|b| b.0 == wparam) {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(window) = shared.gui.window_mut(control) {
                    window.disabled = lparam == 0;
                }
                user::invalidate(&mut shared.gui, control, None, true, false);
                if let Some(task) = shared.gui.ext.get_mut::<TaskDialogs>().0.get_mut(&hwnd) {
                    task.disabled.retain(|&d| d != (radio, wparam));
                    if lparam == 0 {
                        task.disabled.push((radio, wparam));
                    }
                }
            }
            answer(0)
        }
        TDM_SET_PROGRESS_BAR_RANGE | TDM_SET_PROGRESS_BAR_POS | TDM_SET_PROGRESS_BAR_STATE | TDM_SET_MARQUEE_PROGRESS_BAR | TDM_SET_PROGRESS_BAR_MARQUEE => {
            let value = progress(ctx, memory, hwnd, &task, msg, wparam, lparam);
            answer(value)
        }
        // (TDE_CONTENT, TDE_EXPANDED_INFORMATION, TDE_FOOTER,
        // TDE_MAIN_INSTRUCTION.) TDM_SET_ELEMENT_TEXT lays the dialog out
        // again for the new text, where it is; TDM_UPDATE_ELEMENT_TEXT
        // puts the text in the room the element has.
        TDM_SET_ELEMENT_TEXT | TDM_UPDATE_ELEMENT_TEXT if wparam < 4 => {
            // (The text whole as the program sent it, #2170.)
            let units = text(ctx, memory, task.config.instance, crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1);
            let markup = task.config.flags & TDF_ENABLE_HYPERLINKS != 0 && wparam != 3;
            let changed = with_task(ctx, hwnd, |t| {
                let element = [&mut t.config.content, &mut t.config.expanded, &mut t.config.footer, &mut t.config.main];
                *element.into_iter().nth(wparam as usize).unwrap() = units.clone();
                t.clone()
            });
            let Some(changed) = changed else { return answer(0) };
            let (plan, texts) = plan_of(ctx, &changed);
            if msg == TDM_SET_ELEMENT_TEXT && plan != task.plan {
                rebuild(ctx, memory, hwnd);
            } else {
                let control = task.elements[wparam as usize];
                {
                    let mut shared = ctx.shared.borrow_mut();
                    if let Some(window) = shared.gui.window_mut(control) {
                        window.title = String::from_utf16_lossy(if markup { &units } else { &texts[wparam as usize] });
                    }
                    user::invalidate(&mut shared.gui, control, None, true, false);
                }
                if markup {
                    crate::win32::syslink::reread(ctx, control);
                }
            }
            answer(0)
        }
        // TDIE_ICON_MAIN, TDIE_ICON_FOOTER: the icon as the dialog was
        // given one, a handle if its was.
        TDM_UPDATE_ICON => {
            let main = wparam == 0;
            let flag = if main { TDF_USE_HICON_MAIN } else { TDF_USE_HICON_FOOTER };
            let handle = task.config.flags & flag != 0;
            // (lParam whole as the program sent it, #2170.)
            let lparam = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            let icon = if !main && task.config.footer.is_empty() { 0 } else { icon_of(ctx, memory, &task.config, lparam, handle) };
            with_task(ctx, hwnd, |t| {
                if main {
                    (t.config.icon, t.icons.0) = (lparam, icon);
                } else {
                    (t.config.footer_icon, t.icons.1) = (lparam, icon);
                }
            });
            rebuild(ctx, memory, hwnd);
            answer(0)
        }
        // The button's shield (BCM_SETSHIELD, #959), kept for when the
        // dialog's controls are made again; answers 0.
        TDM_SET_BUTTON_ELEVATION_REQUIRED_STATE => {
            if let Some(&(_, control)) = task.buttons.iter().find(|b| b.0 == wparam) {
                user::send(ctx, memory, control, 0x160C, 0, u32::from(lparam != 0));
                with_task(ctx, hwnd, |t| {
                    t.shields.retain(|&id| id != wparam);
                    if lparam != 0 {
                        t.shields.push(wparam);
                    }
                });
            }
            answer(0)
        }
        TDM_SET_ELEMENT_TEXT | TDM_UPDATE_ELEMENT_TEXT => answer(0),
        _ => 0,
    }
}

/// What the dialog returned once it has ended: its radio button and its
/// verification box; its callback hears TDN_DESTROYED.
pub fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> (u32, bool) {
    tell(ctx, memory, hwnd, TDN_DESTROYED, 0);
    let task = ctx.shared.borrow_mut().gui.ext.get_mut::<TaskDialogs>().0.remove(&hwnd);
    let Some(task) = task else { return (0, false) };
    ctx.shared.borrow_mut().gdi.objects.remove(&task.font);
    (task.radio, task.verified)
}

/// The button the dialog opens with the focus on: the default one, or
/// the next one that is not turned off (`entkey3022.c`, #3022; 0: none).
pub(super) fn start_focus(ctx: &ApiContext, dialog: u32, default: u32) -> u32 {
    let buttons = with_task(ctx, dialog, |t| t.buttons.clone()).unwrap_or_default();
    let Some(at) = buttons.iter().position(|b| b.0 == default) else { return 0 };
    let shared = ctx.shared.borrow();
    let on = |control: &u32| shared.gui.window(*control).is_some_and(|w| !w.disabled);
    buttons.iter().cycle().skip(at).take(buttons.len()).map(|b| b.1).find(on).unwrap_or(0)
}

/// Show the dialog and wait for it: the button it ended with, its radio
/// button and its verification box. Where nobody can press a button
/// (headless) it is answered with its defaults.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, config: Config) -> (u32, u32, bool) {
    eprintln!("guest TaskDialog: {} — {} — {}", String::from_utf16_lossy(&config.title), String::from_utf16_lossy(&config.main), String::from_utf16_lossy(&config.content));
    if !user::interactive(ctx, memory) {
        return (config.default_button(), config.first_radio(), config.flags & TDF_VERIFICATION_FLAG_CHECKED != 0);
    }
    let (owner, default) = (config.owner, config.default_button());
    let dialog = open(ctx, memory, config);
    if dialog == 0 {
        return (default, 0, false);
    }
    user::show_window(ctx, memory, dialog, 5);
    let focus = start_focus(ctx, dialog, default);
    if focus != 0 {
        user::set_focus(ctx, memory, focus);
    }
    let result = controls::run_modal_for(ctx, memory, dialog, owner);
    let (radio, verified) = finish(ctx, memory, dialog);
    (if result == u32::MAX { IDCANCEL } else { result }, radio, verified)
}
