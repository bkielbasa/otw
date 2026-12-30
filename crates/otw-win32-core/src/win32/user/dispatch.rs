//! The USER32 calls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{read_cstr_at, write_cstr_at, GuestMemoryAt};

pub(super) fn dispatch_call(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    let name = name_of(name)?;
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    if crate::win32::menu::arg_count(name).is_some() {
        return crate::win32::menu::dispatch(ctx, memory, name, args, count);
    }
    if crate::win32::controls::arg_count(name).is_some() {
        return crate::win32::controls::dispatch(ctx, memory, name, args, count, caller);
    }
    if crate::win32::clipboard::arg_count(name).is_some() {
        return crate::win32::clipboard::dispatch(ctx, memory, name, args, count);
    }
    if crate::win32::rawinput::arg_count(name).is_some() {
        return crate::win32::rawinput::dispatch(ctx, memory, name, args, count);
    }
    if super::affinity::arg_count(name).is_some() {
        return Some(ApiOutcome::new(super::affinity::dispatch(ctx, memory, name, args), count));
    }
    if super::composition::arg_count(name).is_some() {
        return Some(ApiOutcome::new(super::composition::dispatch(ctx, memory, args), count));
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let a = |i: usize| args[i] as i32;
    // A RECT or POINT argument whole: a 64-bit program's may be above
    // 4 GiB (#2019).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    // The display's modes: one implementation for 32- and 64-bit programs.
    if crate::win32::nt6::display::modes_arg_count(name).is_some() {
        let wide: Vec<u64> = args.iter().map(|&v| v as u64).collect();
        return crate::win32::nt6::display::modes_api(ctx, memory, name, &wide).and_then(|v| ok(v as u32));
    }
    ensure_builtin_classes(ctx);

    match name {
        "DefWindowProcA" | "DefMDIChildProcA" | "DefDlgProcA" | "OTW_ButtonProc"
        | "OTW_EditProc" | "OTW_StaticProc" | "OTW_ListBoxProc" | "OTW_ComboBoxProc"
        | "OTW_ScrollBarProc" | "OTW_MDIClientProc" | "OTW_MenuProc" | "OTW_ColorPanelProc"
        | "OTW_RichEditProc" | "OTW_ConsoleProc" | "OTW_OleClipboardProc" | "OTW_AppProc" => {
            ok(builtin_proc(ctx, memory, name, args))
        }
        "DefFrameProcA" => ok(super::mdi::frame_proc(ctx, memory, args[0], args[1], args[2], args[3], args[4])),
        "CreateMDIWindowA" => ok(super::mdi::create_mdi_window(ctx, memory, args)),
        "CallWindowProcA" => ok(call_wndproc(
            ctx, memory, args[0], args[1], args[2], args[3], args[4],
        )),

        // ── Classes ──
        "RegisterClassA" | "RegisterClassExA" => {
            // WNDCLASS, or WNDCLASSEX (cbSize first), in the process's layout.
            let (layout, first) = crate::win32::x64::window_class(name == "RegisterClassExA");
            // (The structure and its class name whole, #2028.)
            let view = crate::win32::x64::View::new_at(memory, &layout, arg(0));
            let field = |memory: &mut dyn GuestMemory, index: usize| view.get32(memory, first + index);
            // A WNDCLASSEX of another size, or one with no name, is no
            // class (#2709).
            let class_va = view.get(memory, first + 9);
            let sized = first == 0 || view.get32(memory, 0) == layout.size(memory.ptr_size() == 8);
            if !sized || class_va == 0 {
                ctx.shared.borrow_mut().last_error = 87;
                return ok(0);
            }
            let style = field(memory, 0);
            // A 64-bit program's procedure above 4 GiB is kept as a thunk
            // (#280).
            let wndproc = view.get_code(ctx, memory, first + 1);
            let cls_extra = field(memory, 2);
            let wnd_extra = field(memory, 3);
            let instance = view.get(memory, first + 4);
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, instance);
            let icon = field(memory, 5);
            let cursor = field(memory, 6);
            let background = field(memory, 7);
            let menu_name = view.get(memory, first + 8);
            // WNDCLASSEX's hIconSm (#875).
            let icon_small = if name == "RegisterClassExA" { field(memory, 10) } else { 0 };
            let class_name = class_name_from(ctx, memory, class_va);
            // Which classes a DLL registers, e.g. a native one in the
            // diagnosis mode (#2198).
            if std::env::var_os("OTW_TRACE_CLASSES").is_some() {
                eprintln!("[class] {name} {class_name:?} instance {instance:#x} style {style:#x}");
            }
            if class_name.is_empty() {
                ctx.shared.borrow_mut().last_error = 123;
                return ok(0);
            }
            // (A copy: the caller's string may be gone before the first
            // window is made, #2709.)
            let menu = classmenu::copied(ctx, memory, menu_name, false);
            let mut shared = ctx.shared.borrow_mut();
            // (The module's own, #2716.)
            let registered = class_lookup::register(&mut shared.gui, ctx.image_base, GuestClass {
                name: class_name,
                wndproc,
                style,
                cls_extra,
                wnd_extra,
                instance,
                icon,
                icon_small,
                cursor,
                background,
                menu,
                // (Windows refuses more than a few hundred; a bogus count
                // does not make a huge class.)
                extra: vec![0; cls_extra.min(MAX_CLASS_EXTRA) as usize],
                ..Default::default()
            });
            match registered {
                Ok(atom) => ok(atom),
                Err(error) => {
                    shared.last_error = error;
                    drop(shared);
                    classmenu::released(ctx, menu);
                    ok(0)
                }
            }
        }
        "UnregisterClassA" => {
            let class_name = class_name_from(ctx, memory, arg(0));
            let gone = class_lookup::unregister(&mut ctx.shared.borrow_mut().gui, ctx.image_base, &class_name, args[1]);
            match gone {
                Ok(menu) => {
                    classmenu::released(ctx, menu);
                    ok(1)
                }
                Err(error) => {
                    ctx.shared.borrow_mut().last_error = error;
                    ok(0)
                }
            }
        }
        "GetClassInfoA" | "GetClassInfoExA" => {
            let class_name = class_name_from(ctx, memory, arg(1));
            let module = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            let class = class_lookup::class_for_info(&ctx.shared.borrow().gui, &class_name, module).cloned();
            match class {
                Some(class) => {
                    // A global or a system class is said to be the asking
                    // module's.
                    let own = class.scope == crate::win32::ClassScope::Local && class.instance != 0;
                    let (layout, first) = crate::win32::x64::window_class(name == "GetClassInfoExA");
                    let view = crate::win32::x64::View::new_at(memory, &layout, arg(2));
                    let values = [
                        class.style,
                        class.wndproc,
                        class.cls_extra,
                        class.wnd_extra,
                        if own { class.instance } else { args[0] },
                        class.icon,
                        class.cursor,
                        class.background,
                        class.menu.ansi,
                        args[1],
                    ];
                    for (index, value) in values.iter().enumerate() {
                        view.set(memory, first + index, *value);
                    }
                    // lpszClassName as the program gave it, whole, and
                    // hInstance as it knows it (#2652).
                    view.set_wide(memory, first + 9, arg(1));
                    let instance = if own { crate::win32::vmem::images::public_address(ctx, memory, class.instance) } else { arg(0) };
                    view.set_wide(memory, first + 4, instance);
                    if name == "GetClassInfoExA" {
                        view.set(memory, first + 10, class.small_icon());
                    }
                    // The procedure as the program gave it (#280).
                    view.set_code(ctx, memory, first + 1, class.wndproc);
                    ok(1)
                }
                None => {
                    ctx.shared.borrow_mut().last_error = 1411;
                    ok(0)
                }
            }
        }
        "GetClassNameA" => {
            let class = ctx
                .shared
                .borrow()
                .gui
                .window(args[0])
                .map(|w| w.class.as_bytes().to_vec())
                .unwrap_or_default();
            let mut class = class;
            class.truncate(args[2].saturating_sub(1) as usize);
            let _ = write_cstr_at(memory, arg(1), &class);
            ok(class.len() as u32)
        }

        // ── Window lifecycle ──
        "CreateWindowExA" => {
            // (Called by CreateWindowExW: a Unicode window, #675.)
            let wide = std::mem::take(&mut ctx.shared.borrow_mut().gui.creating_wide);
            let class = class_name_from(ctx, memory, arg(1));
            let title = if arg(2) >= 0x10000 {
                read_cstr_at(memory, arg(2))
            } else {
                Vec::new()
            };
            let params = CreateParams {
                ex_style: args[0],
                class,
                class_va: args[1],
                title,
                title_va: args[2],
                style: args[3],
                x: a(4),
                y: a(5),
                width: a(6),
                height: a(7),
                parent: args[8],
                menu: args[9],
                instance: crate::win32::vmem::images::internal_address(ctx, memory, arg(10)),
                param: args[11],
                wide,
                title_wide: None,
                from_template: false,
                title_ordinal: None,
                // (The names, hMenu, hInstance and lpParam whole for the
                // CREATESTRUCT, #2063.)
                whole: Some(crate::win32::user::WholeCreate { class: arg(1), title: arg(2), menu: arg(9), instance: arg(10), param: arg(11) }),
            };
            ok(create_window(ctx, memory, params))
        }
        "DestroyWindow" => {
            if destroy_refused(ctx, memory, args[0]) {
                return ok(0);
            }
            // A WH_CBT hook may keep it (HCBT_DESTROYWND, #793).
            if is_window(ctx, args[0]) && cbt_refuses(ctx, memory, HCBT_DESTROYWND, args[0], 0) {
                return ok(0);
            }
            // No such window (its thread ended, #856; destroyed before).
            if names_no_window(ctx, args[0]) {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                return ok(0);
            }
            ok(destroy_window(ctx, memory, args[0]) as u32)
        }
        // (A window that had WS_VISIBLE: 24, not 1. #2330: Windows Server
        // 2025 and 2022, x86 and x64, vis2303.c, run 51860926788.)
        "ShowWindow" => ok(if show_window(ctx, memory, args[0], args[1]) { 24 } else { 0 }),
        "IsWindow" => ok((is_window(ctx, args[0]) || window_owner(ctx, args[0]).0 != 0) as u32),
        "IsWindowVisible" => {
            if let Some(geometry) = foreign_geometry(ctx, args[0]) {
                return ok(geometry.visible as u32);
            }
            ok(is_window_visible(&ctx.shared.borrow().gui, args[0]) as u32)
        }
        // A window that is neither a child nor message-only: owned and
        // pop-up ones too; not the desktop's, none or a made-up one, the
        // last error left (windows-oracle nat2198.c, #2198; Windows 11's
        // comctl32 asks).
        "IsTopLevelWindow" => {
            let shared = ctx.shared.borrow();
            let top = shared.gui.window(args[0]).is_some_and(|w| {
                let child = w.parent != 0 && w.style & WS_CHILD != 0;
                let message_only = w.parent == HWND_MESSAGE || w.owner == HWND_MESSAGE;
                !child && !message_only
            });
            ok(u32::from(top && args[0] != DESKTOP_HWND))
        }
        "IsWindowEnabled" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| !w.disabled)
            .unwrap_or(false) as u32),
        "IsIconic" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| w.minimized)
            .unwrap_or(false) as u32),
        // (A window minimized from maximized is not, until it is restored
        // to maximized: `maximized` keeps where it goes back to, #1855.)
        "IsZoomed" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| w.maximized && !w.minimized)
            .unwrap_or(false) as u32),
        "EnableWindow" => ok(enable_window(ctx, memory, args[0], args[1] != 0) as u32),
        // The text's pointer whole as the message's lParam, as if the
        // program sent it (SendMessage's arguments: the window, the
        // message, wParam, lParam), for its window procedure and
        // DefWindowProc: a 64-bit program's may be above 4 GiB (#2028).
        "SetWindowTextA" => {
            let own = [u64::from(args[0]), u64::from(WM_SETTEXT), 0, arg(1)];
            let result = crate::win32::x64::as_call(ctx, &own, || send(ctx, memory, args[0], WM_SETTEXT, 0, own[3] as u32));
            ok(result.max(1))
        }
        "GetWindowTextA" => {
            if args[2] == 0 {
                return ok(0);
            }
            let own = [u64::from(args[0]), u64::from(WM_GETTEXT), u64::from(args[2]), arg(1)];
            ok(crate::win32::x64::as_call(ctx, &own, || send(ctx, memory, args[0], WM_GETTEXT, args[2], own[3] as u32)))
        }
        "GetWindowTextLengthA" => ok(send(ctx, memory, args[0], WM_GETTEXTLENGTH, 0, 0)),
        "GetParent" => {
            let shared = ctx.shared.borrow();
            ok(shared
                .gui
                .window(args[0])
                .map(|w| {
                    if desktop_child(w) {
                        DESKTOP_HWND
                    } else if w.style & WS_CHILD != 0 {
                        w.parent
                    } else {
                        w.owner
                    }
                })
                .unwrap_or(0))
        }
        "SetParent" => {
            // Another process's window made a child of one of ours (the
            // compositor window of Firefox's GPU process, #206): what it
            // draws shows in ours from now on.
            if crate::win32::xmsg::other_process(ctx, args[0]).is_some() {
                let parent = args[1];
                let ours = parent != 0 && parent != DESKTOP_HWND && is_window(ctx, parent);
                crate::win32::embed::set_host(args[0], if ours { parent } else { 0 });
                crate::win32::embed::publish(ctx);
                return ok(DESKTOP_HWND);
            }
            let mut shared = ctx.shared.borrow_mut();
            let Some(index) = shared.gui.windows.iter().position(|w| w.hwnd == args[0]) else {
                return ok(0);
            };
            // A window is not made a child of itself or of a window
            // under it: NULL, ERROR_INVALID_PARAMETER, nothing changed
            // (gui2261.c "edge", #2261). A program walking up from such
            // a window never ended.
            if args[1] == args[0] || is_descendant(&shared.gui, args[1], args[0]) {
                shared.last_error = 87;
                return ok(0);
            }
            // (#1957) The window goes to the top of its new parent's Z
            // order, even its own parent's, shown or hidden: Windows,
            // notes/zorder1957.md. Total Commander makes its file lists
            // children of its main window, then SetParent's them to it
            // again, above the panels it made before them.
            let mut window = shared.gui.windows.remove(index);
            let previous = window.parent;
            window.parent = args[1];
            shared.gui.windows.push(window);
            let pid = shared.pid;
            crate::win32::kobj::with(|k| k.embed.note_parent(pid, args[0], args[1]));
            invalidate_all(&mut shared.gui, args[0]);
            ok(previous)
        }
        "IsChild" => ok(is_descendant(&ctx.shared.borrow().gui, args[1], args[0]) as u32),
        "GetDesktopWindow" => ok(DESKTOP_HWND),
        // The desktop's: the top of the desktop's Z order, of whichever
        // process (#1846).
        "GetTopWindow" if args[0] == 0 || args[0] == DESKTOP_HWND => ok(crate::win32::zorder::order(ctx).into_iter().find(|(_, e)| e.visible).map_or(0, |(_, e)| e.hwnd)),
        "GetTopWindow" => ok(linked_children(&ctx.shared.borrow().gui, args[0]).last().copied().unwrap_or(0)),
        "GetWindow" => {
            // A top-level window's siblings are the desktop's Z order, every
            // process's windows (#1846).
            let mine = ctx.shared.borrow().gui.window(args[0]).map(crate::win32::zorder::stacked);
            let desktop = match mine {
                Some(stacked) if !stacked || args[1] > 3 => None,
                _ => crate::win32::zorder::siblings(ctx, args[0]),
            };
            let shared = ctx.shared.borrow();
            let gui = &shared.gui;
            let Some(window) = gui.window(args[0]) else {
                // Another process's top-level window.
                let Some((order, entry)) = desktop else {
                    return ok(0);
                };
                let position = order.iter().position(|h| *h == args[0]);
                return ok(match args[1] {
                    0 => order.last().copied().unwrap_or(0),
                    1 => order.first().copied().unwrap_or(0),
                    2 => position.and_then(|p| p.checked_sub(1)).map_or(0, |p| order[p]),
                    3 => position.and_then(|p| order.get(p + 1)).copied().unwrap_or(0),
                    4 => entry.owner,
                    _ => 0,
                });
            };
            let siblings: Vec<u32> = if let Some((order, _)) = desktop {
                order
            } else if window.style & WS_CHILD != 0 {
                linked_children(gui, window.parent)
            } else {
                gui.windows
                    .iter()
                    .filter(|w| w.style & WS_CHILD == 0)
                    .map(|w| w.hwnd)
                    .collect()
            };
            let position = siblings.iter().position(|h| *h == args[0]);
            ok(match args[1] {
                0 => siblings.last().copied().unwrap_or(0),
                1 => siblings.first().copied().unwrap_or(0),
                2 => position
                    .and_then(|p| p.checked_sub(1))
                    .map(|p| siblings[p])
                    .unwrap_or(0),
                3 => position
                    .and_then(|p| siblings.get(p + 1))
                    .copied()
                    .unwrap_or(0),
                4 if desktop_child(window) => 0,
                4 => window.owner,
                5 => linked_children(gui, args[0]).last().copied().unwrap_or(0),
                _ => 0,
            })
        }
        "GetLastActivePopup" => {
            let shared = ctx.shared.borrow();
            ok(shared
                .gui
                .windows
                .iter()
                .rev()
                .find(|w| {
                    w.owner == args[0]
                        && w.visible
                        && w.style & WS_CHILD == 0
                        && !desktop_child(w)
                        && w.class != "#32768"
                })
                .map(|w| w.hwnd)
                .unwrap_or(args[0]))
        }
        // GetWindowThreadProcessId(window, &process): the thread that made
        // it; another process's window names that process.
        "GetWindowThreadProcessId" => {
            let (pid, thread) = window_owner(ctx, args[0]);
            if arg(1) != 0 && pid != 0 {
                let _ = memory.write_u32_at(arg(1), pid);
            }
            if pid == 0 {
                ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
            }
            ok(thread)
        }
        "EnumWindows" | "EnumChildWindows" | "EnumThreadWindows" => {
            // A thread that ended or never was (#873): TRUE, no window,
            // ERROR_INVALID_PARAMETER.
            if name == "EnumThreadWindows" && no_such_thread(ctx, args[0], memory.current_thread()) {
                ctx.shared.borrow_mut().last_error = 87;
                return ok(1);
            }
            let asked = if args[0] == 0 { memory.current_thread() } else { args[0] };
            let (proc_va, _, list) = {
                let shared = ctx.shared.borrow();
                match name {
                    "EnumChildWindows" => {
                        let mut all = Vec::new();
                        fn walk(gui: &GuiState, hwnd: u32, out: &mut Vec<u32>) {
                            for child in linked_children(gui, hwnd).into_iter().rev() {
                                out.push(child);
                                walk(gui, child, out);
                            }
                        }
                        walk(&shared.gui, args[0], &mut all);
                        (args[1], args[2], all)
                    }
                    // (The thread's own top-level windows, #873; another
                    // process's thread has none here.)
                    "EnumThreadWindows" => (
                        args[1],
                        args[2],
                        shared
                            .gui
                            .windows
                            .iter()
                            .rev()
                            .filter(|w| w.style & WS_CHILD == 0 && (w.thread == 0 || w.thread == asked) && crate::win32::tid::process_of(asked).is_none_or(|pid| pid == shared.pid))
                            .map(|w| w.hwnd)
                            .collect(),
                    ),
                    // Every process's top-level windows, in the desktop's
                    // Z order (#1846).
                    _ => (args[0], args[1], Vec::new()),
                }
            };
            let list = if name == "EnumWindows" { crate::win32::zorder::enum_windows(ctx) } else { list };
            // A 64-bit program's lParam whole (#283).
            let lparam = arg(if name == "EnumWindows" { 1 } else { 2 });
            for hwnd in list {
                if memory.call_guest_wide(proc_va, &[u64::from(hwnd), lparam]).unwrap_or(0) as u32 == 0 {
                    break;
                }
            }
            ok(1)
        }
        "FindWindowA" => {
            let class = if arg(0) != 0 {
                Some(class_name_from(ctx, memory, arg(0)))
            } else {
                None
            };
            let title = if arg(1) != 0 {
                Some(crate::win32::unicode::ansi_to_string(&read_cstr_at(memory, arg(1))))
            } else {
                None
            };
            ok(find_any_window(ctx, 0, 0, class.as_deref(), title.as_deref()))
        }

        // ── Window data ──
        "GetWindowLongA" => {
            let shared = ctx.shared.borrow();
            let Some(window) = shared.gui.window(args[0]) else {
                return ok(0);
            };
            let index = a(1);
            ok(match index {
                -4 => window.wndproc,
                -6 => window.instance,
                -8 => {
                    if desktop_child(window) {
                        0
                    } else if window.style & WS_CHILD != 0 {
                        window.parent
                    } else {
                        window.owner
                    }
                }
                -12 => window.id,
                -16 => reported_style(window),
                -20 => reported_ex_style(window),
                -21 => window.user_data as u32,
                i if i >= 0 => {
                    let i = i as usize;
                    if i + 4 <= window.extra.len() {
                        u32::from_le_bytes([
                            window.extra[i],
                            window.extra[i + 1],
                            window.extra[i + 2],
                            window.extra[i + 3],
                        ])
                    } else {
                        0
                    }
                }
                _ => 0,
            })
        }
        "SetWindowLongA" => {
            let index = a(1);
            let value = args[2];
            // GWL_STYLE and GWL_EXSTYLE: WM_STYLECHANGING and
            // WM_STYLECHANGED around the change (#634).
            if index == -16 || index == -20 {
                return ok(set_style(ctx, memory, args[0], index, value).unwrap_or(0));
            }
            let mut shared = ctx.shared.borrow_mut();
            let x64 = shared.x64;
            let Some(window) = shared.gui.window_mut(args[0]) else {
                return ok(0);
            };
            let previous = match index {
                -4 => std::mem::replace(&mut window.wndproc, value),
                -6 => std::mem::replace(&mut window.instance, value),
                -8 => std::mem::replace(&mut window.owner, value),
                -12 => std::mem::replace(&mut window.id, value),
                -21 => std::mem::replace(&mut window.user_data, u64::from(value)) as u32,
                i if i >= 0 => {
                    let i = i as usize;
                    if i + 4 <= window.extra.len() {
                        let previous = u32::from_le_bytes([
                            window.extra[i],
                            window.extra[i + 1],
                            window.extra[i + 2],
                            window.extra[i + 3],
                        ]);
                        window.extra[i..i + 4].copy_from_slice(&value.to_le_bytes());
                        // DWL_DLGPROC: 4 in a 32-bit process (a 64-bit
                        // one's DWLP_DLGPROC is 8, `x64::set_window_long_ptr`).
                        if i == 4 && window.class == "#32770" && !x64 {
                            window.dlg_proc = value;
                        }
                        previous
                    } else {
                        0
                    }
                }
                _ => 0,
            };
            ok(previous)
        }
        "GetPropA" | "RemovePropA" => {
            let key = prop_key(ctx, memory, arg(1));
            let mut shared = ctx.shared.borrow_mut();
            let Some(window) = shared.gui.window_mut(args[0]) else {
                return ok(0);
            };
            let value = window
                .props
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| *v)
                .unwrap_or(0);
            // A 64-bit program's value that does not fit 32 bits, whole.
            let whole = window.wide_props.iter().find(|(k, v)| *k == key && *v as u32 == value).map(|(_, v)| *v);
            if name == "RemovePropA" {
                // The last property takes the place of the one removed, as
                // EnumProps then lists them (`dc1913.c`, #1913).
                if let Some(at) = window.props.iter().position(|(k, _)| *k == key) {
                    window.props.swap_remove(at);
                }
                window.wide_props.retain(|(k, _)| *k != key);
            }
            drop(shared);
            ok(match whole {
                Some(whole) => crate::win32::x64::give_back(ctx, whole),
                None => value,
            })
        }
        "SetPropA" => {
            let key = prop_key(ctx, memory, arg(1));
            let mut shared = ctx.shared.borrow_mut();
            let Some(window) = shared.gui.window_mut(args[0]) else {
                return ok(0);
            };
            window.wide_props.retain(|(k, _)| *k != key);
            drop(shared);
            let whole = arg(2);
            let name_at = arg(1);
            let mut shared = ctx.shared.borrow_mut();
            // A property named by a string is a global atom on Windows:
            // its first spelling is the one EnumProps gives (#1913).
            if name_at >= 0x10000 && !shared.global_atoms.iter().any(|a| a.eq_ignore_ascii_case(&key)) {
                let spelled = String::from_utf8_lossy(&read_cstr_at(memory, name_at)).into_owned();
                shared.global_atoms.push(spelled);
            }
            let Some(window) = shared.gui.window_mut(args[0]) else {
                return ok(0);
            };
            if whole != u64::from(args[2]) {
                window.wide_props.push((key.clone(), whole));
            }
            // A property set again keeps its place (`dc1913.c`).
            match window.props.iter_mut().find(|(k, _)| *k == key) {
                Some(entry) => entry.1 = args[2],
                None => window.props.push((key, args[2])),
            }
            ok(1)
        }
        // EnumProps(window, callback) and EnumPropsEx(window, callback,
        // lParam): the window's properties in the order they were set,
        // each name a string (its atom's first spelling) or, an integer
        // atom, the atom; the callback's last answer, or -1 with none or
        // no window (`dc1913.c`, run 51602372777; Double Commander, #1913).
        "EnumPropsA" | "EnumPropsW" | "EnumPropsExA" | "EnumPropsExW" => {
            let wide = name.ends_with('W');
            let lparam = name.contains("Ex").then(|| arg(2));
            let props: Vec<(String, u64)> = {
                let shared = ctx.shared.borrow();
                let Some(window) = shared.gui.window(args[0]) else {
                    return ok(u32::MAX);
                };
                window
                    .props
                    .iter()
                    .map(|(key, value)| {
                        let whole = window.wide_props.iter().find(|(k, v)| k == key && *v as u32 == *value).map_or(u64::from(*value), |(_, v)| *v);
                        let spelled = shared.global_atoms.iter().find(|a| a.eq_ignore_ascii_case(key)).cloned().unwrap_or_else(|| key.clone());
                        (spelled, whole)
                    })
                    .collect()
            };
            let mut last = u32::MAX;
            for (spelled, data) in props {
                let atom = spelled.strip_prefix('#').and_then(|n| n.parse::<u16>().ok());
                let text = match atom {
                    Some(_) => None,
                    None if wide => Some(spelled.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>()),
                    None => Some(crate::win32::unicode::string_to_ansi(&spelled).into_iter().chain([0]).collect()),
                }
                .map(|bytes| {
                    let at = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap_or(0);
                    let _ = memory.write_bytes(at, &bytes);
                    at
                });
                let name_arg = text.map_or_else(|| u64::from(atom.unwrap_or(0)), u64::from);
                let mut call = vec![u64::from(args[0]), name_arg, data];
                call.extend(lparam);
                last = memory.call_guest_wide(args[1], &call).unwrap_or(0) as u32;
                if let Some(at) = text {
                    ctx.shared.borrow_mut().heap.free(at);
                }
                if last == 0 {
                    break;
                }
            }
            ok(last)
        }
        "GetDlgCtrlID" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| w.id)
            .unwrap_or(0)),

        // ── Geometry ──
        "GetClientRect" => {
            // Another process's window (Firefox's GPU process sizes its
            // drawing by the browser window, #206).
            let foreign = foreign_geometry(ctx, args[0]);
            if std::env::var_os("OTW_TRACE_EMBED").is_some() && crate::win32::xmsg::other_process(ctx, args[0]).is_some() {
                eprintln!("[embed] process {:#x}: GetClientRect of another process's window {:#x}: {foreign:?}", ctx.shared.borrow().pid, args[0]);
            }
            if let Some(geometry) = foreign {
                let _ = gdi::write_rect_at(memory, arg(1), Rect::new(0, 0, geometry.client.0, geometry.client.1));
                return ok(1);
            }
            let size = if args[0] == DESKTOP_HWND || args[0] == 0 {
                Some(ctx.shared.borrow().gui.screen)
            } else {
                ctx.shared.borrow().gui.window(args[0]).map(client_size)
            };
            let Some((w, h)) = size else {
                return ok(0);
            };
            let _ = gdi::write_rect_at(memory, arg(1), Rect::new(0, 0, w, h));
            ok(1)
        }
        // SetWindowRgn(window, region, redraw): the window takes the
        // region's shape (window coordinates); the system owns the region
        // from then on and deletes it (as Wine does at once: the window
        // keeps a copy). A null region gives the window its rectangle back.
        "SetWindowRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            if shared.gui.window(args[0]).is_none() {
                return ok(0);
            }
            let region = if args[1] == 0 {
                None
            } else {
                match shared.gdi.objects.get(&args[1]) {
                    Some(crate::win32::gdi::GdiObject::Region(region)) => Some(region.normalized()),
                    _ => return ok(0),
                }
            };
            if args[1] != 0 {
                shared.gdi.objects.remove(&args[1]);
            }
            if let Some(window) = shared.gui.window_mut(args[0]) {
                window.region = region;
            }
            if args[2] != 0 {
                invalidate_all(&mut shared.gui, args[0]);
            }
            shared.gui.mark_dirty();
            ok(1)
        }
        // GetWindowRgn(window, region): a copy of the window region into
        // `region`, and its kind; ERROR (0) when the window has none.
        // GetWindowRgnBox(window, RECT*): its bounding box.
        "GetWindowRgn" | "GetWindowRgnBox" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(region) = shared.gui.window(args[0]).and_then(|w| w.region.clone()) else {
                return ok(0);
            };
            let kind = crate::win32::gdi::region_kind(&region);
            if name == "GetWindowRgnBox" {
                drop(shared);
                return ok(if gdi::write_rect_at(memory, arg(1), region.bounds()).is_some() { kind } else { 0 });
            }
            match shared.gdi.objects.get_mut(&args[1]) {
                Some(crate::win32::gdi::GdiObject::Region(target)) => {
                    *target = region;
                    ok(kind)
                }
                _ => ok(0),
            }
        }
        "GetWindowRect" => {
            if let Some(geometry) = foreign_geometry(ctx, args[0]) {
                let (l, t, r, b) = geometry.rect;
                let _ = gdi::write_rect_at(memory, arg(1), Rect::new(l, t, r, b));
                return ok(1);
            }
            if !is_window(ctx, args[0]) {
                return ok(0);
            }
            let rect = window_screen_rect(&ctx.shared.borrow().gui, args[0]);
            let _ = gdi::write_rect_at(memory, arg(1), rect);
            ok(1)
        }
        // (A mirrored window's client x grows to the left from its client
        // area's right edge, #811.)
        "ClientToScreen" | "ScreenToClient" => {
            use crate::win32::GuestMemoryAt;
            let point = arg(1);
            let x = memory.read_u32_at(point).unwrap_or(0) as i32;
            let y = memory.read_u32_at(point + 4).unwrap_or(0) as i32;
            let gui = &ctx.shared.borrow().gui;
            let (nx, ny) = if name == "ClientToScreen" {
                rtl::client_to_screen(gui, args[0], x, y)
            } else {
                rtl::screen_to_client(gui, args[0], x, y)
            };
            let _ = memory.write_u32_at(point, nx as u32);
            let _ = memory.write_u32_at(point + 4, ny as u32);
            ok(1)
        }
        // (Mirrored windows' x times -1, a RECT's left and right swapped,
        // #811.)
        "MapWindowPoints" => {
            use crate::win32::GuestMemoryAt;
            let count = args[3].min(4096);
            let mut points: Vec<(i32, i32)> = (0..count)
                .map(|index| {
                    let va = arg(2) + u64::from(index) * 8;
                    (memory.read_u32_at(va).unwrap_or(0) as i32, memory.read_u32_at(va + 4).unwrap_or(0) as i32)
                })
                .collect();
            let result = rtl::map_points(&ctx.shared.borrow().gui, args[0], args[1], &mut points);
            for (index, (x, y)) in points.into_iter().enumerate() {
                let va = arg(2) + index as u64 * 8;
                let _ = memory.write_u32_at(va, x as u32);
                let _ = memory.write_u32_at(va + 4, y as u32);
            }
            ok(result)
        }
        "WindowFromPoint" => {
            let (x, y) = (a(0), a(1));
            // Another process's window over this one's there (#1846).
            let other = crate::win32::zorder::other_at(ctx, x, y);
            if other != 0 {
                return ok(other);
            }
            ok(window_from_point(ctx, memory, x, y).unwrap_or(DESKTOP_HWND))
        }
        "ChildWindowFromPoint" => ok(child_window_from_point(&ctx.shared.borrow().gui, args[0], a(1), a(2), 0)),
        "RealChildWindowFromPoint" => ok(real_child_window_from_point(&ctx.shared.borrow().gui, args[0], a(1), a(2))),
        "MoveWindow" => {
            let flags = 0x4 | 0x10 | if args[5] == 0 { 0x8 } else { 0 };
            ok(set_window_pos(ctx, memory, args[0], 0, a(1), a(2), a(3), a(4), flags) as u32)
        }
        "SetWindowPos" => ok(set_window_pos(
            ctx,
            memory,
            args[0],
            args[1],
            a(2),
            a(3),
            a(4),
            a(5),
            args[6],
        ) as u32),
        "BringWindowToTop" => {
            ok(set_window_pos(ctx, memory, args[0], 0, 0, 0, 0, 0, 0x1 | 0x2) as u32)
        }
        "BeginDeferWindowPos" => {
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_handle();
            shared.gui.deferred.insert(handle, Vec::new());
            ok(handle)
        }
        "DeferWindowPos" => {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(list) = shared.gui.deferred.get_mut(&args[0]) {
                list.push([
                    args[1], args[2], args[3], args[4], args[5], args[6], args[7],
                ]);
                ok(args[0])
            } else {
                ok(0)
            }
        }
        "EndDeferWindowPos" => {
            let list = ctx
                .shared
                .borrow_mut()
                .gui
                .deferred
                .remove(&args[0])
                .unwrap_or_default();
            // (Placed together, #2167.)
            end_defer_window_pos(ctx, memory, &list);
            ok(1)
        }
        "GetWindowPlacement" => {
            let shared = ctx.shared.borrow();
            let Some(window) = shared.gui.window(args[0]) else {
                return ok(0);
            };
            let show = if window.minimized {
                2
            } else if window.maximized {
                3
            } else {
                1
            };
            // (A maximized window's normal place is where SW_RESTORE puts
            // it, #996, #954: run 50504955567's "normal 20 20 220 170".)
            let normal = restore_rect(window).filter(|_| window.maximized).unwrap_or(Rect::sized(window.x, window.y, window.width, window.height));
            // WPF_RESTORETOMAXIMIZED: maximized, or minimized from there
            // (#1855, `minmax1855.c`: flags 2 with show 3 and with show 2).
            let flags = if window.maximized { 2 } else { 0 };
            let values = [
                44u32,
                flags,
                show,
                u32::MAX,
                u32::MAX,
                u32::MAX,
                u32::MAX,
                normal.left as u32,
                normal.top as u32,
                normal.right as u32,
                normal.bottom as u32,
            ];
            drop(shared);
            // (At the WINDOWPLACEMENT's whole address, #2028.)
            for (index, value) in values.iter().enumerate() {
                let _ = memory.write_u32_at(arg(1) + index as u64 * 4, *value);
            }
            ok(1)
        }
        "SetWindowPlacement" => {
            let show = memory.read_u32_at(arg(1) + 8).unwrap_or(1);
            let hidden = ctx.shared.borrow().gui.window(args[0]).is_some_and(|w| !w.visible);
            if placement_shows_first(hidden, show) {
                show_window(ctx, memory, args[0], show);
            }
            let rect = gdi::read_rect_at(memory, arg(1) + 28).unwrap_or_default();
            // USER keeps restored placements on the work area: a rectangle
            // that would be off screen keeps the current position.
            let (sw, sh) = ctx.shared.borrow().gui.screen;
            let work = work_area(&ctx.shared.borrow().gui);
            let current = ctx
                .shared
                .borrow()
                .gui
                .window(args[0])
                .map(|w| Rect::sized(w.x, w.y, w.width, w.height));
            if let Some(current) = current {
                let sane_size = rect.width() > 0
                    && rect.height() > 0
                    && rect.width() <= 4 * sw
                    && rect.height() <= 4 * sh;
                let (width, height) = if sane_size {
                    (rect.width().min(sw), rect.height().min(work.height()))
                } else {
                    (current.width(), current.height())
                };
                let visible =
                    rect.intersect(&work).width() >= 32 && rect.intersect(&work).height() >= 16;
                let (x, y) = if visible && sane_size {
                    (rect.left, rect.top)
                } else {
                    (current.left, current.top)
                };
                let x = x.clamp(work.left, (work.right - width).max(work.left));
                let y = y.clamp(work.top, (work.bottom - height).max(work.top));
                set_window_pos(ctx, memory, args[0], 0, x, y, width, height, 0x4 | 0x10);
            }
            let visible = ctx
                .shared
                .borrow()
                .gui
                .window(args[0])
                .map(|w| w.visible)
                .unwrap_or(false);
            if visible || show != 0 {
                show_window(ctx, memory, args[0], show);
            }
            ok(1)
        }
        "AdjustWindowRect" | "AdjustWindowRectEx" => {
            let ex = if name == "AdjustWindowRectEx" {
                args[3]
            } else {
                0
            };
            let metrics = frame_metrics(&ctx.shared.borrow().gui);
            ok(adjust_window_rect_with(&metrics, memory, arg(0), args[1], args[2] != 0, ex))
        }
        "ShowOwnedPopups" => ok(1),
        "LockWindowUpdate" => ok(1),

        // ── Painting ──
        // (The PAINTSTRUCT whole, #2028.)
        "BeginPaint" => ok(begin_paint_at(ctx, memory, args[0], arg(1))),
        "EndPaint" => {
            let hdc = crate::win32::x64::View::new_at(memory, &crate::win32::x64::PAINTSTRUCT, arg(1)).get32(memory, 0);
            end_paint(ctx, args[0], hdc);
            ok(1)
        }
        "GetDC" | "GetWindowDC" | "GetDCEx" => {
            let window_dc = name == "GetWindowDC" || (name == "GetDCEx" && args[2] & 1 != 0);
            let target = if args[0] == 0 || args[0] == DESKTOP_HWND {
                DcTarget::Screen
            } else if is_window(ctx, args[0]) {
                DcTarget::Window {
                    hwnd: args[0],
                    client: !window_dc,
                    paint: None,
                }
            } else if !window_dc {
                // Another process's window (#2130).
                return ok(crate::win32::embed::foreign_dc(ctx, args[0]).unwrap_or(0));
            } else {
                return ok(0);
            };
            let screen = matches!(target, DcTarget::Screen);
            let mut shared = ctx.shared.borrow_mut();
            // (Mirrored for a WS_EX_LAYOUTRTL window, #805.)
            let dc = crate::win32::gdi::mirror::window_dc(&mut shared, target);
            // The screen's DC from here is the desktop's (WindowFromDC).
            if screen && dc != 0 {
                shared.ext.get_mut::<crate::win32::gdi::DesktopDcs>().0.insert(dc);
            }
            ok(dc)
        }
        "ReleaseDC" => {
            if crate::win32::embed::release_foreign_dc(ctx, args[1]) {
                return ok(1);
            }
            let mut shared = ctx.shared.borrow_mut();
            shared.gdi.dcs.remove(&args[1]);
            shared.ext.get_mut::<crate::win32::gdi::DesktopDcs>().0.remove(&args[1]);
            crate::win32::see_through::update_holes(&mut shared, args[0]);
            ok(1)
        }
        "InvalidateRect" => {
            let rect = gdi::read_rect_at(memory, arg(1));
            let mut shared = ctx.shared.borrow_mut();
            if args[0] == 0 {
                let tops: Vec<u32> = shared
                    .gui
                    .windows
                    .iter()
                    .filter(|w| w.style & WS_CHILD == 0)
                    .map(|w| w.hwnd)
                    .collect();
                for top in tops {
                    invalidate_all(&mut shared.gui, top);
                }
            } else {
                let rect = device_rect(&shared.gui, args[0], rect);
                invalidate(&mut shared.gui, args[0], rect, args[2] != 0, false);
            }
            ok(1)
        }
        "ValidateRect" => {
            let given = gdi::read_rect_at(memory, arg(1));
            let mut shared = ctx.shared.borrow_mut();
            let rect = device_rect(&shared.gui, args[0], given);
            validate(&mut shared.gui, args[0], rect);
            ok(1)
        }
        "RedrawWindow" => {
            const RDW_INVALIDATE: u32 = 0x1;
            const RDW_INTERNALPAINT: u32 = 0x2;
            const RDW_ERASE: u32 = 0x4;
            const RDW_VALIDATE: u32 = 0x8;
            const RDW_NOINTERNALPAINT: u32 = 0x10;
            const RDW_FRAME: u32 = 0x400;
            const RDW_ALLCHILDREN: u32 = 0x80;
            const RDW_UPDATENOW: u32 = 0x100;
            let flags = args[3];
            let rect = gdi::read_rect_at(memory, arg(1));
            let rect = if args[2] != 0 {
                match ctx.shared.borrow().gdi.objects.get(&args[2]) {
                    Some(gdi::GdiObject::Region(region)) => Some(region.bounds()),
                    _ => rect,
                }
            } else {
                rect
            };
            let hwnd = if args[0] == 0 {
                ctx.shared.borrow().gui.main_hwnd
            } else {
                args[0]
            };
            let rect = device_rect(&ctx.shared.borrow().gui, hwnd, rect);
            {
                let mut shared = ctx.shared.borrow_mut();
                if flags & RDW_INVALIDATE != 0 {
                    invalidate(
                        &mut shared.gui,
                        hwnd,
                        rect,
                        flags & RDW_ERASE != 0,
                        flags & RDW_ALLCHILDREN != 0,
                    );
                }
                if flags & RDW_FRAME != 0 {
                    if let Some(window) = shared.gui.window_mut(hwnd) {
                        window.nc_dirty = true;
                    }
                }
                if flags & RDW_VALIDATE != 0 {
                    validate(&mut shared.gui, hwnd, rect);
                }
                // One WM_PAINT even with nothing invalid (winit's
                // request_redraw, #2010); RDW_NOINTERNALPAINT takes a pending
                // one back.
                if flags & RDW_INTERNALPAINT != 0 {
                    queuestatus::to_paint(&mut shared.gui, hwnd);
                }
                if let Some(window) = shared.gui.window_mut(hwnd) {
                    if flags & RDW_INTERNALPAINT != 0 {
                        window.internal_paint = true;
                    } else if flags & RDW_NOINTERNALPAINT != 0 {
                        window.internal_paint = false;
                    }
                }
            }
            if flags & RDW_UPDATENOW != 0 {
                update_window(ctx, memory, hwnd);
            }
            ok(1)
        }
        "UpdateWindow" => {
            update_window(ctx, memory, args[0]);
            ok(1)
        }
        "GetUpdateRect" => {
            let bounds = ctx
                .shared
                .borrow()
                .gui
                .window(args[0])
                .map(|w| rtl::client_rect_flip(w, w.update.bounds()))
                .unwrap_or_default();
            // (NULL is the whole pointer's 0: a RECT at 0x8_0000_0000 has a
            // low half of 0, #2123.)
            if arg(1) != 0 {
                let _ = gdi::write_rect_at(memory, arg(1), bounds);
            }
            if args[2] != 0 && !bounds.is_empty() {
                erase_if_pending(ctx, memory, args[0]);
            }
            ok((!bounds.is_empty()) as u32)
        }
        "ScrollWindow" | "ScrollWindowEx" => {
            let (hwnd, dx, dy) = (args[0], a(1), a(2));
            let rect = gdi::read_rect_at(memory, arg(3));
            scroll_window(ctx, hwnd, dx, dy, rect);
            ok(1)
        }

        // ── Messages ──
        "GetMessageA" => {
            // (Through GetMessageW: characters as UTF-16, #691.)
            let wide = std::mem::take(&mut ctx.shared.borrow_mut().gui.fetching_wide);
            // (A window that is none, a range Windows refuses: at once,
            // the MSG untouched, #2367.)
            if let Some(refused) = get_refused(ctx, args[1], args[2], args[3]) {
                return ok(refused);
            }
            // The MSG whole, taken before the wait runs other calls (#2028).
            let msg = arg(0);
            // On a shared desktop, wait by yielding to the other programs:
            // the call is made again when this program next runs.
            if memory.can_yield() {
                if let Some(message) =
                    fetch_message(ctx, memory, args[1], args[2], args[3], true, false)
                {
                    write_fetched(ctx, memory, msg, message, wide);
                    get_message_hooks(ctx, memory, msg, true);
                    return ok((message.message != WM_QUIT) as u32);
                }
                crate::win32::procs::waits(ctx, memory.current_thread());
                if memory.yield_now() {
                    return ok(0);
                }
            }
            // A thread with another under it comes off the CPU while it has
            // nothing (the one under it runs: WiX's Burn has its engine's
            // loop on the first thread, its user interface's on another).
            if let Some(message) = fetch_message(ctx, memory, args[1], args[2], args[3], true, false) {
                write_fetched(ctx, memory, msg, message, wide);
                get_message_hooks(ctx, memory, msg, true);
                return ok((message.message != WM_QUIT) as u32);
            }
            if crate::win32::sync::suspend_for_messages(ctx, memory, crate::win32::sync::asleep::GET_MESSAGE) {
                return ok(1);
            }
            let message = fetch_message(ctx, memory, args[1], args[2], args[3], true, true);
            let message = message.unwrap_or(GuestMessage {
                hwnd: 0,
                message: WM_QUIT,
                wparam: 0,
                lparam: 0,
            });
            write_fetched(ctx, memory, msg, message, wide);
            get_message_hooks(ctx, memory, msg, true);
            ok((message.message != WM_QUIT) as u32)
        }
        "PeekMessageA" => {
            let wide = std::mem::take(&mut ctx.shared.borrow_mut().gui.fetching_wide);
            let msg = arg(0);
            let remove = args[4] & 1 != 0;
            // For a window that is not there (destroyed, #445; a value
            // that never was one, #2367): nothing, whatever waits.
            if window_filter(ctx, args[1]).is_none() {
                // (The host's events all the same, as a look that found
                // nothing takes them: a loop of such calls stops nothing.)
                memory.pump(false);
                ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
                return ok(0);
            }
            // (PM_QS_*: only those kinds, #1687.)
            match fetch_filtered(ctx, memory, MessageFilter { hwnd: args[1], min: args[2], max: args[3] }, peek_kinds(args[4]), remove, false) {
                Some(message) => {
                    write_fetched(ctx, memory, msg, message, wide);
                    get_message_hooks(ctx, memory, msg, remove);
                    ok(1)
                }
                None => ok(0),
            }
        }
        "WaitMessage" => {
            loop {
                advance_timed_script(ctx, memory);
                crate::win32::xmsg::take(ctx);
                let thread = memory.current_thread();
                let ready = {
                    let mut shared = ctx.shared.borrow_mut();
                    let now = shared.ticks();
                    messages_for(&shared.gui, now, thread)
                        || activation_waits_for(&shared.gui, thread)
                        || deactivation_waits_for(&shared.gui, thread)
                        // Only windows that are shown get painted.
                        || paint_order(&shared.gui).iter().any(|h| {
                            owned_by(&shared.gui, *h, thread)
                                && is_visible_chain(&shared.gui, *h)
                                && shared
                                    .gui
                                    .window(*h)
                                    .map(|w| !w.update.is_empty() || w.nc_dirty || w.internal_paint)
                                    .unwrap_or(false)
                        })
                        || {
                            let _ = &mut shared;
                            false
                        }
                };
                if ready || memory.stopping() {
                    break;
                }
                // Other threads of the program run while this one waits.
                if run_others_or_script(ctx, memory) {
                    continue;
                }
                // A thread with another under it comes off the CPU until a
                // message comes, as in GetMessage: NSIS's Banner plug-in
                // waits so on a thread of its own while the installer's
                // goes on (Firefox's uninstaller hung with its banner).
                if crate::win32::sync::suspend_for_messages(ctx, memory, crate::win32::sync::asleep::WAIT_MESSAGE) {
                    return ok(1);
                }
                if !memory.has_host() {
                    // Headless: wait as GetMessage does (scripted input, idle
                    // exit), then leave the message for the PeekMessage that
                    // follows.
                    if let Some(message) = fetch_message(ctx, memory, 0, 0, 0, true, true) {
                        // A program whose loop ignores the idle WM_QUIT ends
                        // once it has been idle a few times over.
                        if message.message == WM_QUIT && ctx.shared.borrow().gui.idle_exits >= 3 {
                            return Some(ApiOutcome {
                                wide: None,
                                value: 0,
                                arg_count: count,
                                exit_code: Some(0),
                            });
                        }
                        ctx.shared.borrow_mut().gui.posted.push_front(message);
                    }
                    break;
                }
                crate::win32::procs::waits(ctx, thread);
                if memory.yield_now() {
                    return ok(0);
                }
                // (What another process asked of this one, #1528.)
                crate::win32::remote::serve(ctx, memory);
                memory.pump(true);
            }
            let current = memory.current_thread();
            crate::win32::procs::pumped(ctx, memory, current);
            ok(1)
        }
        "MsgWaitForMultipleObjects" => {
            crate::win32::xmsg::take(ctx);
            let messages = {
                let shared = ctx.shared.borrow();
                !shared.gui.queue.is_empty()
                    || !shared.gui.posted.is_empty()
                    || !shared.gui.input.is_empty()
            };
            let current = memory.current_thread();
            crate::win32::procs::pumped(ctx, memory, current);
            if !messages {
                crate::win32::procs::waits(ctx, memory.current_thread());
                if memory.yield_now() {
                    return ok(0);
                }
                memory.pump(true);
            }
            ok(if messages { args[0] } else { 0x0102 })
        }
        "TranslateMessage" => {
            let message = read_message_at(memory, arg(0));
            if message.message == WM_KEYDOWN || message.message == WM_SYSKEYDOWN {
                let mut shared = ctx.shared.borrow_mut();
                let posted = shared.gui.posted.len();
                post_key_chars(&mut shared.gui, message.hwnd, Some(message.lparam));
                if shared.gui.posted.len() != posted {
                    super::queuestatus::translated(&mut shared.gui, memory.current_thread());
                }
            }
            // Nonzero for a key message, whether it typed a character or
            // not (Alt, F10, an arrow, a key let go), 0 for any other, a
            // character message too (windows-oracle altkeys2233.c, #2233).
            ok(u32::from(matches!(message.message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP)))
        }
        "DispatchMessageA" => {
            let message = read_message_at(memory, arg(0));
            // A window that is gone, and a message with a pointer (never
            // posted) for another thread's window, reach no procedure
            // (#2392: msg2392.c `threads`, with WM_GETTEXT). A timer's own
            // procedure is called as before.
            let timer = message.message == WM_TIMER && message.lparam != 0;
            let refused = if message.hwnd != 0 && !timer && names_no_window(ctx, message.hwnd) {
                Some(ERROR_INVALID_WINDOW_HANDLE)
            } else if crate::win32::xmsg::sync_only(message.message) && other_thread_of(ctx, message.hwnd, memory.current_thread()).is_some() {
                Some(crate::win32::xmsg::ERROR_MESSAGE_SYNC_ONLY)
            } else {
                None
            };
            if let Some(code) = refused {
                ctx.shared.borrow_mut().last_error = code;
                return ok(0);
            }
            ok(dispatch_message(ctx, memory, message))
        }
        "SendMessageA" => {
            let debug = std::env::var_os("OTW_DEBUG_REBAR").is_some() && matches!(args[1], 0x401 | 0x406 | 0x40A | 0x40B);
            if debug {
                let words: Vec<u32> = (0..20u64).map(|i| memory.read_u32_at(arg(3) + i * 4).unwrap_or(0)).collect();
                eprintln!("[rebar] msg={:#x} band={} info={:x?}", args[1], args[2], words);
            }
            // (A W sender's or an A sender's, #1588.)
            let result = crate::win32::unicode::send_in_form(ctx, memory, args[0], args[1], args[2], args[3], send);
            if let Ok(target) = std::env::var("OTW_DEBUG_SEND") {
                if u32::from_str_radix(target.trim_start_matches("0x"), 16).ok() == Some(args[0]) {
                    let after: Vec<u32> = (0..4).map(|i| memory.read_u32_at(arg(3).wrapping_add(i * 4)).unwrap_or(0)).collect();
                    eprintln!("[send] {:#x} msg={:#x} w={:#x} l={:#x} -> {:#x} l*={:x?}", args[0], args[1], args[2], args[3], result, after);
                }
            }
            ok(result)
        }
        "PostMessageA" => {
            if is_broadcast(args[0]) {
                // (The last error is left as it was: #871.)
                crate::win32::fonts::installed::program_broadcast(ctx, args[1]);
                let tops = broadcast_windows(&ctx.shared.borrow().gui, true);
                for top in tops {
                    post(ctx, top, args[1], args[2], args[3]);
                }
            } else if args[0] != 0 && !is_window(ctx, args[0]) {
                // No such window (destroyed, #445): Windows refuses it.
                ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
                return ok(0);
            } else {
                post(ctx, args[0], args[1], args[2], args[3]);
            }
            ok(1)
        }
        // To a thread of this process, for its loop alone; to any other,
        // the process's queue.
        "PostThreadMessageA" => {
            // A thread of another process (thread ids are system-wide):
            // into that thread's queue there (`xmsg::take`).
            let me = ctx.shared.borrow().pid;
            // (One that has made no USER call has no queue yet, #879.)
            let other = crate::win32::tid::process_of(args[0]).filter(|&pid| pid != me);
            if other.is_some() && crate::win32::tid::made_no_user_call(args[0]) {
                ctx.shared.borrow_mut().last_error = 1444; // ERROR_INVALID_THREAD_ID
                return ok(0);
            }
            if let Some(pid) = other {
                let message = crate::win32::xmsg::Message { id: 0, high: (0, 0), from: me, thread: args[0], hwnd: 0, message: args[1], wparam: args[2], lparam: args[3], wide: false, kind: crate::win32::xmsg::Kind::Posted, data: None };
                crate::win32::xmsg::deliver_to(pid, message);
                return ok(1);
            }
            // A thread of this process that ended (#856), or an id no
            // thread has (#873): ERROR_INVALID_THREAD_ID.
            if crate::win32::sync::thread_ended(ctx, args[0]) || no_such_thread(ctx, args[0], memory.current_thread()) {
                ctx.shared.borrow_mut().last_error = 1444;
                return ok(0);
            }
            if crate::win32::sync::thread_exists(ctx, args[0]) {
                let message = GuestMessage { hwnd: 0, message: args[1], wparam: args[2], lparam: args[3] };
                ctx.shared.borrow_mut().gui.thread_posted.push_back((args[0], message));
                crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
            } else {
                post(ctx, 0, args[1], args[2], args[3]);
            }
            ok(1)
        }
        "PostQuitMessage" => {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.quit = true;
            shared.gui.quit_thread = memory.current_thread();
            shared.gui.quit_code = args[0];
            shared.gui.arrived();
            ok(0)
        }
        // (TRUE after ReplyMessage too, as measured on Windows: #847.)
        "InSendMessage" => ok(u32::from(in_send_message_ex(ctx, memory.current_thread()) != 0)),
        // ReplyMessage(result): an LRESULT, a 64-bit program's whole.
        "ReplyMessage" => {
            let result = arg(0);
            ok(reply_message(ctx, memory, result))
        }
        "SetMessageQueue" => ok(1),
        "GetMessagePos" => {
            let (x, y) = ctx.shared.borrow().gui.message_pos;
            ok(make_long(x, y))
        }
        "GetMessageTime" => ok(ctx.shared.borrow().gui.message_time),
        "SetWindowsHookExA" => {
            if std::env::var_os("OTW_TRACE_HOOKS").is_some() {
                eprintln!("[hook] set {} proc={:#x} thread={}", a(0), args[1], args[3]);
            }
            // (kind, procedure, module, thread id: 0 for all threads)
            if let Some(error) = hook_refused(ctx, a(0), args[1], args[2], args[3], memory.current_thread()) {
                ctx.shared.borrow_mut().last_error = error;
                return ok(0);
            }
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_handle();
            shared.gui.hooks.push(GuestHook {
                handle,
                kind: a(0),
                proc_va: args[1],
                thread: args[3],
                owner: memory.current_thread(),
            });
            drop(shared);
            // (The DLL its procedure is in stays while the hook does.)
            crate::win32::modrefs::hooked(ctx, handle, args[1]);
            let shared = ctx.shared.borrow_mut();
            // A low-level hook sees the whole desktop's input (#803).
            if matches!(a(0), crate::win32::llhook::WH_KEYBOARD_LL | crate::win32::llhook::WH_MOUSE_LL) && args[1] != 0 {
                let pid = shared.pid;
                drop(shared);
                crate::win32::llhook::register(pid, memory.current_thread(), handle, a(0), crate::win32::llhook::user_timeout());
            }
            ok(handle)
        }
        "UnhookWindowsHookEx" => {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            // A hook for a thread that ended since: refused, the last
            // error left as it was (#856, threadend.c).
            if let Some(index) = gui.dead_hooks.iter().position(|&h| h == args[0]) {
                gui.dead_hooks.swap_remove(index);
                return ok(0);
            }
            if !gui.hooks.iter().any(|h| h.handle == args[0] && h.proc_va != 0) {
                // ERROR_INVALID_HOOK_HANDLE
                drop(shared);
                ctx.shared.borrow_mut().last_error = 1404;
                return ok(0);
            }
            crate::win32::llhook::unregister(shared.pid, args[0]);
            let gui = &mut shared.gui;
            if gui.running_hooks.iter().any(|r| r.handle == args[0]) {
                // Running: kept, passed over, until it returns (#793).
                for hook in gui.hooks.iter_mut().filter(|h| h.handle == args[0]) {
                    hook.proc_va = 0;
                }
            } else {
                gui.hooks.retain(|h| h.handle != args[0]);
            }
            drop(shared);
            crate::win32::modrefs::hooks_gone(ctx, memory);
            ok(1)
        }
        "CallNextHookEx" => ok(call_next_hook(ctx, memory, args).unwrap_or(0)),
        // WH_SYSMSGFILTER, then WH_MSGFILTER (#802).
        // (The MSG whole, #2062.)
        "CallMsgFilterA" => ok(u32::from(crate::win32::inputhook::call_msg_filter(ctx, memory, arg(0), args[1]))),
        "SetTimer" => {
            // A UINT_PTR: a 64-bit program's id whole (#307). Without a
            // window, an existing window-less timer's id sets that one
            // again and any other gets a fresh unused id (#2624).
            let id = arg(1);
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            let id = if args[0] == 0 {
                shared.gui.windowless_timer_id(id)
            } else {
                id
            };
            shared
                .gui
                .timers
                .retain(|t| !(t.hwnd == args[0] && t.id == id));
            shared.gui.timers.push(GuestTimer {
                hwnd: args[0],
                thread: memory.current_thread(),
                id,
                interval: args[2],
                proc_va: args[3],
                due: now + args[2].max(10) as u64,
            });
            drop(shared);
            ok(crate::win32::x64::give_back(ctx, id))
        }
        "KillTimer" => {
            // The timer of a window that is no more (#856).
            if args[0] != 0 && names_no_window(ctx, args[0]) {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                return ok(0);
            }
            let id = arg(1);
            let mut shared = ctx.shared.borrow_mut();
            let before = shared.gui.timers.len();
            shared
                .gui
                .timers
                .retain(|t| !(t.hwnd == args[0] && t.id == id));
            ok((before != shared.gui.timers.len()) as u32)
        }

        // ── Input state ──
        "GetFocus" => ok(ctx.shared.borrow().gui.focus_hwnd),
        "SetFocus" => ok(set_focus(ctx, memory, args[0])),
        "GetActiveWindow" => ok(ctx.shared.borrow().gui.active_hwnd),
        // The system's, whichever process's window it is (#138).
        "GetForegroundWindow" => ok(crate::win32::kobj::with(|k| k.foreground_window())),
        "SetActiveWindow" => {
            let previous = ctx.shared.borrow().gui.active_hwnd;
            activate(ctx, memory, args[0], 1);
            ok(previous)
        }
        "SetForegroundWindow" => ok(set_foreground_window(ctx, memory, args[0]) as u32),
        // FlashWindow(hwnd, invert): the previous state, whether active.
        "FlashWindow" => ok(flash_window(ctx, args[0], args[1] != 0)),
        // FlashWindowEx(FLASHWINFO*): cbSize, hwnd, dwFlags, uCount,
        // dwTimeout (the handle pointer-sized).
        "FlashWindowEx" => {
            let x64 = memory.ptr_size() == 8;
            let (hwnd_at, flags_at) = if x64 { (8, 16) } else { (4, 8) };
            let hwnd = memory.read_u32_at(arg(0) + hwnd_at).unwrap_or(0);
            let flags = memory.read_u32_at(arg(0) + flags_at).unwrap_or(0);
            // FLASHW_CAPTION (1), FLASHW_TRAY (2); FLASHW_STOP is 0.
            ok(flash_window(ctx, hwnd, flags & 2 != 0))
        }
        "AllowSetForegroundWindow" => {
            let pid = ctx.shared.borrow().pid;
            ok(crate::win32::kobj::with(|k| k.allow_foreground(pid, args[0])) as u32)
        }
        // (The lock only keeps background processes from taking the
        // foreground, which they may not here anyway.)
        "LockSetForegroundWindow" => ok(1),
        "GetCapture" => ok(ctx.shared.borrow().gui.capture),
        // DragDetect(hwnd, POINT pt in screen coordinates): the window has
        // the mouse while its loop runs; TRUE when the pointer left the
        // drag rectangle with the left button held (#742).
        "DragDetect" => {
            ctx.shared.borrow_mut().gui.capture = args[0];
            let dragged = drag_detect(ctx, memory, (a(1), a(2)), 0);
            // ReleaseCapture's: the window hears it lost the mouse.
            if args[0] != 0 && ctx.shared.borrow().gui.capture == args[0] {
                ctx.shared.borrow_mut().gui.capture = 0;
                send(ctx, memory, args[0], WM_CAPTURECHANGED, 0, 0);
            }
            ok(u32::from(dragged))
        }
        // (A menu bar's loop keeps the mouse: both answer 0, #2286.)
        "SetCapture" | "ReleaseCapture" if crate::win32::menu::keeps_capture(&ctx.shared.borrow().gui, memory.current_thread()) => ok(0),
        "SetCapture" => {
            if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                eprintln!("[input] SetCapture {:#x} (was {:#x})", args[0], ctx.shared.borrow().gui.capture);
            }
            ok(set_capture(ctx, memory, args[0]))
        }
        "ReleaseCapture" => {
            if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                eprintln!("[input] ReleaseCapture (was {:#x})", ctx.shared.borrow().gui.capture);
            }
            set_capture(ctx, memory, 0);
            ok(1)
        }
        "GetKeyState" | "GetAsyncKeyState" => {
            let vk = (args[0] & 0xFF) as usize;
            // GetAsyncKeyState: the keyboard now, its "pressed since"
            // bit one for every caller (#2088); as the keys routed here
            // when nothing tells of the keyboard.
            if name == "GetAsyncKeyState" {
                if let Some(state) = crate::win32::keystate::held::asked(vk) {
                    return ok(state as i16 as i32 as u32);
                }
            } else {
                keys_before_reading(ctx);
            }
            let shared = ctx.shared.borrow();
            // GetKeyState: as of the key and button messages taken, toggle
            // bits too (the lock keys', #2097); GetAsyncKeyState: the
            // keyboard now (`keystate`).
            let keys = if name == "GetKeyState" { &shared.gui.keys } else { &shared.gui.async_keys };
            let state = side_state(keys, vk).unwrap_or_else(|| keys.get(vk).copied().unwrap_or(0));
            ok(if name == "GetKeyState" {
                key_state_value(state)
            } else if state & 0x80 != 0 {
                0xFFFF_8000
            } else {
                0
            })
        }
        "GetKeyboardState" => {
            keys_before_reading(ctx);
            let mut keys = ctx.shared.borrow().gui.keys.clone();
            for vk in 0xA0..=0xA5 {
                if let Some(state) = side_state(&keys, vk) {
                    keys[vk] = state;
                }
            }
            let _ = memory.write_bytes_at(arg(0), &keys);
            ok(1)
        }
        "GetCursorPos" => {
            use crate::win32::GuestMemoryAt;
            let (x, y) = ctx.shared.borrow().gui.cursor;
            let _ = memory.write_u32_at(arg(0), x as u32);
            let _ = memory.write_u32_at(arg(0) + 4, y as u32);
            ok(1)
        }
        "GetCursorInfo" => {
            // CURSORINFO { cbSize, flags, hCursor, ptScreenPos }: what
            // Qt's drag reads for the cursor to draw its drag image with.
            let shared = ctx.shared.borrow();
            let (x, y) = shared.gui.cursor;
            let handle = shared.gui.shown.cursor_handle();
            drop(shared);
            let wide = memory.ptr_size() == 8;
            // (At the CURSORINFO's whole address, #2028.)
            let info = arg(0);
            let point = if wide { info + 16 } else { info + 12 };
            let _ = memory.write_u32_at(info + 4, u32::from(handle != 0));
            let _ = memory.write_ptr_at(info + 8, u64::from(handle));
            let _ = memory.write_u32_at(point, x as u32);
            let _ = memory.write_u32_at(point + 4, y as u32);
            ok(1)
        }
        "SetCursorPos" => {
            ctx.shared.borrow_mut().gui.cursor = (a(0), a(1));
            crate::win32::gdi::duplicate::drew();
            ok(1)
        }
        "ClipCursor" => ok(1),
        "SetCursor" => {
            // A cursor the program made shows its own image (#666: Qt's
            // drag cursors carry the dragged picture).
            let image = cursor_image(ctx, args[0]);
            let shared = ctx.shared.borrow();
            shared.gui.shown.set_cursor_image(args[0], image);
            ok(shared.gui.shown.set_cursor_handle(args[0]))
        }
        "GetCursor" => ok(ctx.shared.borrow().gui.shown.cursor_handle()),
        "GetDoubleClickTime" => ok(super::session_small::double_click_time()),
        "GetKBCodePage" => ok(437),
        // SetProcessDefaultLayout(layout): LAYOUT_RTL mirrors the
        // windows made afterwards with no parent or owner;
        // GetProcessDefaultLayout(&layout) (#811).
        "SetProcessDefaultLayout" => {
            let mut shared = ctx.shared.borrow_mut();
            let set = rtl::set_process_layout(shared.ext.get_mut::<rtl::ProcessLayout>(), args[0]);
            match set {
                Ok(()) => ok(1),
                Err(error) => {
                    shared.last_error = error;
                    ok(0)
                }
            }
        }
        "GetProcessDefaultLayout" => {
            if arg(0) == 0 {
                ctx.shared.borrow_mut().last_error = 998; // ERROR_NOACCESS
                return ok(0);
            }
            let layout = ctx.shared.borrow().ext.find::<rtl::ProcessLayout>().copied().unwrap_or_default();
            ok(u32::from(memory.write_u32_at(arg(0), layout.0).is_some()))
        }

        // ── Caret ──
        "CreateCaret" => {
            // (A DIB section's look is the program's bits as they are now.)
            gdi::sync_in(memory, &mut ctx.shared.borrow_mut(), args[1]);
            create_caret(ctx, args[0], args[1], a(2), a(3));
            ok(1)
        }
        "SetCaretPos" => ok(u32::from(set_caret_pos(ctx, a(0), a(1)))),
        "GetCaretPos" => {
            let (x, y) = {
                let shared = ctx.shared.borrow();
                (shared.gui.caret.1, shared.gui.caret.2)
            };
            use crate::win32::GuestMemoryAt;
            let _ = memory.write_u32_at(arg(0), x as u32);
            let _ = memory.write_u32_at(arg(0) + 4, y as u32);
            ok(1)
        }
        "ShowCaret" => ok(u32::from(show_caret(ctx, args[0], true))),
        "HideCaret" => ok(u32::from(show_caret(ctx, args[0], false))),
        "DestroyCaret" => ok(u32::from(destroy_caret(ctx, 0))),

        // ── Rectangles ──
        "SetRect" => {
            let _ = gdi::write_rect_at(memory, arg(0), Rect::new(a(1), a(2), a(3), a(4)));
            ok(1)
        }
        "SetRectEmpty" => {
            let _ = gdi::write_rect_at(memory, arg(0), Rect::default());
            ok(1)
        }
        "CopyRect" => {
            let rect = gdi::read_rect_at(memory, arg(1)).unwrap_or_default();
            let _ = gdi::write_rect_at(memory, arg(0), rect);
            ok(1)
        }
        "EqualRect" => ok((gdi::read_rect_at(memory, arg(0)) == gdi::read_rect_at(memory, arg(1))) as u32),
        "IsRectEmpty" => ok(gdi::read_rect_at(memory, arg(0))
            .map(|r| r.is_empty())
            .unwrap_or(true) as u32),
        "InflateRect" => {
            let rect = gdi::read_rect_at(memory, arg(0)).unwrap_or_default();
            let _ = gdi::write_rect_at(
                memory,
                arg(0),
                Rect::new(
                    rect.left - a(1),
                    rect.top - a(2),
                    rect.right + a(1),
                    rect.bottom + a(2),
                ),
            );
            ok(1)
        }
        "OffsetRect" => {
            let rect = gdi::read_rect_at(memory, arg(0)).unwrap_or_default();
            let _ = gdi::write_rect_at(memory, arg(0), rect.offset(a(1), a(2)));
            ok(1)
        }
        "PtInRect" => ok(gdi::read_rect_at(memory, arg(0))
            .map(|r| r.contains(a(1), a(2)))
            .unwrap_or(false) as u32),
        "IntersectRect" => {
            let r1 = gdi::read_rect_at(memory, arg(1)).unwrap_or_default();
            let r2 = gdi::read_rect_at(memory, arg(2)).unwrap_or_default();
            let result = r1.intersect(&r2);
            let _ = gdi::write_rect_at(memory, arg(0), result);
            ok((!result.is_empty()) as u32)
        }
        "UnionRect" => {
            let r1 = gdi::read_rect_at(memory, arg(1)).unwrap_or_default();
            let r2 = gdi::read_rect_at(memory, arg(2)).unwrap_or_default();
            let result = r1.union(&r2);
            let _ = gdi::write_rect_at(memory, arg(0), result);
            ok((!result.is_empty()) as u32)
        }
        "SubtractRect" => {
            let r1 = gdi::read_rect_at(memory, arg(1)).unwrap_or_default();
            let r2 = gdi::read_rect_at(memory, arg(2)).unwrap_or_default();
            let region = Region::from_rect(r1).subtract_rect(&r2);
            let result = if region.rects.len() == 1 {
                region.rects[0]
            } else {
                r1
            };
            let _ = gdi::write_rect_at(memory, arg(0), result);
            ok((!result.is_empty()) as u32)
        }
        "FillRect" | "FrameRect" | "InvertRect" | "DrawFocusRect" => {
            let rect = gdi::read_rect_at(memory, arg(1)).unwrap_or_default();
            let brush = if count > 2 { args[2] } else { 0 };
            let brush = if brush != 0 && brush <= 31 {
                SYSBRUSH_BASE + (brush - 1) * 4
            } else {
                brush
            };
            let fill = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.fill_of(&attrs, brush)
            };
            let reach = |dctx: &gdi::DrawCtx| {
                Some(match name {
                    "FillRect" => gdi::Reach::filling(dctx.rect_rounded(rect.left, rect.top, rect.right, rect.bottom), matches!(fill, gfx::Fill::Solid(_))),
                    // (An empty rectangle's focus goes a pixel past it.)
                    _ => gdi::Reach::inside(dctx.rect(rect.left, rect.top, rect.right, rect.bottom)).wider(1),
                })
            };
            gdi::with_dc_in(ctx, memory, args[0], reach, |target, dctx| {
                let device = dctx.rect(rect.left, rect.top, rect.right, rect.bottom);
                match name {
                    "FillRect" => target.fill_rect(
                        dctx.rect_rounded(rect.left, rect.top, rect.right, rect.bottom),
                        &fill,
                        gfx::R2_COPYPEN,
                        dctx.brush_origin(),
                        dctx.mono,
                    ),
                    "FrameRect" => {
                        let band = Region::from_rect(device).subtract_rect(&device.inflate(-1, -1));
                        for piece in band.rects {
                            target.fill_rect(
                                piece,
                                &fill,
                                gfx::R2_COPYPEN,
                                dctx.brush_origin(),
                                dctx.mono,
                            );
                        }
                    }
                    "InvertRect" => {
                        target.pat_blt(device, &gfx::Fill::Solid(0), 0x55, (0, 0), dctx.mono)
                    }
                    _ => {
                        // Dotted XOR rectangle.
                        let mut points = Vec::new();
                        for x in device.left..device.right {
                            points.push((x, device.top));
                            points.push((x, device.bottom - 1));
                        }
                        for y in device.top + 1..device.bottom - 1 {
                            points.push((device.left, y));
                            points.push((device.right - 1, y));
                        }
                        for (x, y) in points {
                            if (x + y) % 2 == 0 {
                                target.plot(x, y, 0xFFFFFF, 7);
                            }
                        }
                    }
                }
            });
            ok(1)
        }
        "DrawEdge" => {
            let rect = gdi::read_rect_at(memory, arg(1)).unwrap_or_default();
            let edge = args[2];
            let colors = |outer_raised: bool| {
                if outer_raised {
                    (sys_color(22), sys_color(21))
                } else {
                    (sys_color(16), sys_color(20))
                }
            };
            // (The inner lines of a rectangle under four pixels lie outside.)
            let reach = |dctx: &gdi::DrawCtx| Some(gdi::Reach::inside(dctx.rect(rect.left, rect.top, rect.right, rect.bottom)).wider(2));
            gdi::with_dc_in(ctx, memory, args[0], reach, |target, dctx| {
                let device = dctx.rect(rect.left, rect.top, rect.right, rect.bottom);
                let mut painter = Painter {
                    surface: target.surface,
                    clip: target.clip.clone(),
                    ox: 0,
                    oy: 0,
                    mirror: None,
                    zoom: Default::default(),
                };
                let (otl, obr) = colors(edge & 0x1 != 0);
                let (itl, ibr) = if edge & 0x4 != 0 {
                    (sys_color(20), sys_color(16))
                } else {
                    (sys_color(21), sys_color(22))
                };
                painter.edge(device, otl, itl, obr, ibr);
            });
            ok(1)
        }
        "DrawIcon" => ok(1),

        // ── Text ──
        "DrawTextA" | "DrawTextExA" => {
            let length = a(2);
            let text = if length < 0 {
                read_cstr_at(memory, arg(1))
            } else {
                memory
                    .read_bytes_at(arg(1), length as usize)
                    .unwrap_or_default()
            };
            // (A count of 0 draws and measures nothing: 0, the rectangle
            // as it was, as measured on Windows, #1405; DrawTextEx too,
            // ctl2261.c, #2261.)
            if length == 0 {
                return ok(0);
            }
            let wide = crate::win32::unicode::ansi_to_wide(&text);
            // (The RECT whole too, #2063.)
            let (height, modified) = gdi::draw_text_modify(ctx, memory, args[0], &wide, arg(3), args[4]);
            // DT_MODIFYSTRING: each cut line written over the string at
            // its place, then a NUL; DrawTextA no further than the string
            // was long ("a\b" cut to "a..." is "a..", "W" stays "W":
            // dtell1496.c `dta` lines, #1496).
            for (place, cut) in modified {
                let at = crate::win32::unicode::wide_to_ansi(&wide[..place]).len();
                let mut bytes = crate::win32::unicode::wide_to_ansi(&cut);
                bytes.push(0);
                bytes.truncate(text.len().saturating_sub(at));
                memory.write_bytes_at(arg(1).wrapping_add(at as u64), &bytes);
            }
            ok(height as u32)
        }
        "GrayStringA" => {
            // GrayString(hdc, hbr, proc, data, count, x, y, cx, cy)
            // (lpData whole: the text or the procedure's lParam, #2180.)
            let (hdc, brush, output_proc, data, length) = (args[0], args[1], args[2], arg(3), a(4));
            let at = (a(5), a(6), a(7), a(8));
            ok(gray_string(ctx, memory, hdc, brush, output_proc, data, length, at))
        }
        // DrawStateA: DrawStateW's text in the code page (#2003).
        "DrawStateA" => {
            let kind = args[9] & 0xF;
            if kind != painting::DST_TEXT && kind != painting::DST_PREFIXTEXT {
                return ok(0);
            }
            // (lData, the text, whole, #2180.)
            let bytes = match a(4) {
                -1 => Vec::new(),
                0 => crate::win32::read_cstr_at(memory, arg(3)),
                length => memory.read_bytes_at(arg(3), length.max(0) as usize).unwrap_or_default(),
            };
            let text = crate::win32::unicode::ansi_to_wide(&bytes);
            ok(painting::draw_state_text(ctx, memory, args[0], &text, a(5), a(6), args[9]))
        }
        "TabbedTextOutA" | "GetTabbedTextExtentA" => {
            // (The text and the tab stops at their whole addresses, #2028.)
            let (hdc, text_va, length) = if name == "TabbedTextOutA" {
                (args[0], arg(3), a(4))
            } else {
                (args[0], arg(1), a(2))
            };
            let (tab_count, tabs_va) = if name == "TabbedTextOutA" {
                (args[5], arg(6))
            } else {
                (args[3], arg(4))
            };
            let text = memory
                .read_bytes_at(text_va, length.max(0) as usize)
                .unwrap_or_default();
            // (GetTabbedTextExtentA of no text is 0, where the W function
            // gives the line height, #1405.)
            if length == 0 && name == "GetTabbedTextExtentA" {
                return ok(0);
            }
            let tabs = tab_stops(memory, tab_count, tabs_va);
            // In a TrueType font the A functions are the W ones: each
            // piece DrawText's line, kerned (Windows, #890, run
            // 50469340782: TabbedTextOutA of "AVATAR To office" in DejaVu
            // Sans 16 inks 127 pixels and returns 128, as TabbedTextOutW
            // and DT_CALCRECT do, where TextOutA inks 135).
            if crate::win32::ttfont::is_truetype(ctx, hdc) && !crate::win32::emfdc::is_recording(ctx, hdc) {
                let at = (name == "TabbedTextOutA").then(|| (a(1), a(2)));
                return ok(crate::win32::ttfont::tabbed_text(ctx, memory, hdc, &crate::win32::unicode::ansi_to_wide(&text), &tabs, at));
            }
            let (_, height) = gdi::text_extent(ctx, hdc, b"X");
            let pieces: Vec<&[u8]> = text.split(|b| *b == b'\t').collect();
            let widths: Vec<i32> = pieces.iter().map(|part| gdi::text_extent(ctx, hdc, part).0).collect();
            let (offsets, x) = tab_offsets(&widths, &tabs, tab_default(ctx, hdc));
            let segments: Vec<(i32, Vec<u8>)> = offsets.into_iter().zip(pieces).map(|(at, part)| (at, part.to_vec())).collect();
            if name == "TabbedTextOutA" && crate::win32::emfdc::is_recording(ctx, hdc) {
                // On a metafile DC each run is an ExtTextOut, as Windows
                // draws it (#359).
                let (ox, oy) = (a(1), a(2));
                for (offset, part) in segments.iter().filter(|(_, part)| !part.is_empty()) {
                    crate::win32::emfdc::record_text_line(ctx, memory, hdc, ox + offset, oy, None, part);
                }
            } else if name == "TabbedTextOutA" {
                let (ox, oy) = (a(1), a(2));
                for (offset, part) in &segments {
                    gdi::text_line(ctx, memory, hdc, ox + offset, oy, &crate::win32::unicode::ansi_to_wide(part), None);
                }
            }
            ok(make_long(x, height))
        }

        // ── Resources ──
        "LoadStringA" => {
            // (The module as the subsystem knows it, #2171.)
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            let entry = load_string_entry(ctx, memory, instance, args[1]);
            // (A block that is not there: FindResource's last error;
            // a string that is, with a buffer length of 0: -1.
            // `resenum2450.c`, #2450.)
            if let Err(error) = &entry {
                ctx.shared.borrow_mut().last_error = *error;
            }
            let text = entry.map(|(_, units)| crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units)).unwrap_or_default();
            if arg(2) == 0 || args[3] == 0 {
                return ok(if arg(2) != 0 && !text.is_empty() { u32::MAX } else { 0 });
            }
            let copied = text.len().min(args[3] as usize - 1);
            let _ = write_cstr_at(memory, arg(2), &text[..copied]);
            ok(copied as u32)
        }
        "LoadStringW" => ok(load_string_w(ctx, memory, args)),
        // A resource's name whole (a 64-bit program's above 4 GiB whose
        // low half is under 0x10000 is no ID), a file's path whole, the
        // module as the subsystem knows it (#2171).
        "LoadCursorA" => {
            // A cursor of the program's own resources shows its image
            // (#709).
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            if instance != 0 {
                let name = res_name_at(memory, arg(1));
                if let Some(handle) = cursor_resource(ctx, memory, instance, &name) {
                    return ok(handle);
                }
            }
            // The system cursors (IDC_ARROW, IDC_SIZEWE and so on): one
            // shared handle each.
            if let Some(shape) = (arg(1) < 0x10000).then(|| crate::win32::cursor::Shape::from_id(args[1])).flatten() {
                return ok(shape.handle());
            }
            // A module's cursor that is not there: NULL, the last error
            // ERROR_RESOURCE_TYPE_NOT_FOUND (measured, `resuse2483.c`,
            // #2483).
            let name = res_name_at(memory, arg(1));
            if instance != 0 && find_group(ctx, memory, instance, 12, &name).is_none() {
                return ok(0);
            }
            let mut shared = ctx.shared.borrow_mut();
            ok(shared.alloc_user_handle())
        }
        "LoadIconA" => {
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            ok(load_icon_at(ctx, memory, instance, arg(1)))
        }
        "LoadImageA" => {
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            if args[2] == 0 {
                return ok(super::load_bitmap::load_image_bitmap(ctx, memory, instance, arg(1), (a(3), a(4)), args[5]));
            }
            if args[2] == 1 {
                // IMAGE_ICON: from an .ico file, or the resource's image
                // nearest cx (none: the system's size), planes and all
                // (#2106).
                let size = a(3);
                if args[5] & 0x10 != 0 {
                    return ok(load_icon_file(ctx, memory, arg(1), if size > 0 { size } else { 32 }));
                }
                if size > 0 {
                    return ok(load_icon_sized_at(ctx, memory, instance, arg(1), size));
                }
                return ok(load_icon_at(ctx, memory, instance, arg(1)));
            }
            // IMAGE_CURSOR from a .cur or .ani file, or the program's
            // resources (#709).
            if args[2] == 2 && args[5] & 0x10 != 0 {
                return ok(load_cursor_file(ctx, memory, arg(1), (args[3] as i32, args[4] as i32)));
            }
            if args[2] == 2 && instance != 0 {
                let name = res_name_at(memory, arg(1));
                if let Some(handle) = cursor_resource(ctx, memory, instance, &name) {
                    return ok(handle);
                }
            }
            // IMAGE_CURSOR: the system's OCR_* cursors.
            if args[2] == 2 && args[5] & 0x10 == 0 {
                if let Some(shape) = (arg(1) < 0x10000).then(|| crate::win32::cursor::Shape::from_id(args[1])).flatten() {
                    return ok(shape.handle());
                }
            }
            // (A module's cursor that is not there, as LoadCursor's.)
            let name = res_name_at(memory, arg(1));
            if args[2] == 2 && instance != 0 && find_group(ctx, memory, instance, 12, &name).is_none() {
                return ok(0);
            }
            let mut shared = ctx.shared.borrow_mut();
            ok(shared.alloc_user_handle())
        }
        "LoadBitmapA" => {
            let instance = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            ok(load_bitmap_at(ctx, memory, instance, arg(1)))
        }
        "DestroyCursor" | "DestroyIcon" => {
            ctx.shared.borrow_mut().ext.get_mut::<CursorImages>().0.remove(&args[0]);
            super::icon_planes::forget_icon_planes(ctx, args[0]);
            ok(1)
        }
        "LoadCursorFromFileA" => ok(load_cursor_file(ctx, memory, arg(0), (0, 0))),
        "CreateCursor" => {
            // (instance, x hot spot, y, width, height, AND plane, XOR
            // plane): monochrome, rows padded to a WORD (#709).
            let (width, height) = (a(3), a(4));
            let plane = (width.clamp(0, 256) as usize).div_ceil(16) * 2 * height.clamp(0, 256) as usize;
            let and = memory.read_bytes_at(arg(5), plane).unwrap_or_default();
            let xor = memory.read_bytes_at(arg(6), plane).unwrap_or_default();
            let image = crate::win32::cursor::PointerImage::from_planes(width, height, &and, &xor, (a(1), a(2)));
            if image.is_none() {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return ok(0);
            }
            let handle = new_cursor(ctx, image);
            if let Some(planes) = super::icon_planes::IconPlanes::of_bits(width, height, &and, &xor) {
                super::icon_planes::remember_icon_planes(ctx, handle, super::icon_planes::IconPlanes { hot: Some((a(1), a(2))), ..planes });
            }
            ok(handle)
        }
        "CreateIcon" | "CreateIconIndirect" => {
            let handle = ctx.shared.borrow_mut().alloc_user_handle();
            let mut made = None;
            if name == "CreateIconIndirect" {
                // (The ICONINFO whole, #2106.)
                if let Some((image, planes)) = icon_indirect_image(ctx, memory, arg(0)) {
                    made = Some(image);
                    if let Some(planes) = planes {
                        super::icon_planes::remember_icon_planes(ctx, handle, planes);
                    }
                }
            } else if args[3] == 1 && args[4] == 1 {
                // CreateIcon(instance, width, height, 1 plane, 1 bit, AND
                // bits, XOR bits): monochrome planes, rows padded to a
                // WORD, as CreateCursor's (#2081).
                let (width, height) = (a(1), a(2));
                let plane = (width.clamp(0, 256) as usize).div_ceil(16) * 2 * height.clamp(0, 256) as usize;
                let and = memory.read_bytes_at(arg(5), plane).unwrap_or_default();
                let xor = memory.read_bytes_at(arg(6), plane).unwrap_or_default();
                made = crate::win32::cursor::PointerImage::from_planes(width, height, &and, &xor, (width / 2, height / 2));
                if let Some(planes) = super::icon_planes::IconPlanes::of_bits(width, height, &and, &xor) {
                    super::icon_planes::remember_icon_planes(ctx, handle, planes);
                }
            }
            if let Some(image) = made {
                // An icon to draw, too (#875): Qt makes a window's
                // icons so and gives them with WM_SETICON.
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.icons.insert(handle, crate::win32::icon::Icon::of_pointer(&image));
                shared.ext.get_mut::<CursorImages>().0.insert(handle, std::sync::Arc::new(image));
            }
            ok(handle)
        }

        // ── System ──
        // At the calling thread's DPI (#23: 96 for an unaware one).
        "GetSystemMetrics" => {
            // SM_SWAPBUTTON: SwapMouseButton's setting (#2261).
            if args[0] == 23 {
                return ok(u32::from(super::session_small::buttons_swapped()));
            }
            let shared = ctx.shared.borrow();
            let dpi = crate::win32::dpi::thread_dpi(&shared, memory.current_thread());
            ok(system_metric_for_dpi(&shared.gui, args[0], dpi) as u32)
        }
        // (An index past COLOR_MENUBAR, 30, is no colour: 0, gui2261.c, #2261.)
        "GetSysColor" => ok(if args[0] > 30 { 0 } else { gfx::rgb_to_colorref(sys_color(args[0])) }),
        "GetSysColorBrush" => ok(SYSBRUSH_BASE + args[0].min(30) * 4),
        "SystemParametersInfoA" => {
            let answer = system_parameters_info_a(ctx, memory, args);
            tell_if_asked(ctx, memory, args, answer);
            ok(answer)
        }
        "MessageBeep" => {
            crate::win32::dlls::registry::message_beep(ctx);
            ok(1)
        }
        "MessageBoxA" => {
            let text = read_cstr_at(memory, arg(1));
            let caption = read_cstr_at(memory, arg(2));
            ok(crate::win32::controls::message_box(
                ctx, memory, args[0], &text, &caption, args[3],
            ))
        }
        // No help engine: HELP_QUIT (closing a help window that is not
        // open) succeeds; requests to show help fail.
        "WinHelpA" => ok(u32::from(args[2] == 2)),
        "RegisterWindowMessageA" | "RegisterClipboardFormatA" => {
            let text = String::from_utf8_lossy(&read_cstr_at(memory, arg(0))).into_owned();
            ok(register_message(ctx, &text))
        }

        // ── Strings ──
        "CharNextA" => {
            // (The string and the pointer returned whole, #2028.)
            let byte = memory.read_bytes_at(arg(0), 1).map(|b| b[0]).unwrap_or(0);
            ok(crate::win32::x64::give_back(ctx, if byte == 0 { arg(0) } else { arg(0) + 1 }))
        }
        "CharPrevA" => ok(crate::win32::x64::give_back(ctx, if arg(1) > arg(0) {
            arg(1) - 1
        } else {
            arg(0)
        })),
        "CharUpperA" | "CharLowerA" => {
            // (A character by value under 0x10000, else the string whole,
            // and given back whole, #2028.)
            if arg(0) < 0x10000 {
                let ch = args[0] as u8;
                return ok(if name == "CharUpperA" {
                    ch.to_ascii_uppercase()
                } else {
                    ch.to_ascii_lowercase()
                } as u32);
            }
            let text = crate::kernel::memory::read_long_cstr_at(memory, arg(0));
            let converted = if name == "CharUpperA" {
                text.to_ascii_uppercase()
            } else {
                text.to_ascii_lowercase()
            };
            let _ = memory.write_bytes_at(arg(0), &converted);
            ok(crate::win32::x64::give_back(ctx, arg(0)))
        }
        "CharLowerBuffA" | "CharUpperBuffA" => {
            let bytes = memory
                .read_bytes_at(arg(0), args[1] as usize)
                .unwrap_or_default();
            let converted = if name == "CharLowerBuffA" {
                bytes.to_ascii_lowercase()
            } else {
                bytes.to_ascii_uppercase()
            };
            let _ = memory.write_bytes_at(arg(0), &converted);
            ok(args[1])
        }
        "OemToCharA" | "CharToOemA" => {
            // Between the code pages, as Windows converts (#787).
            let text = read_cstr_at(memory, arg(0));
            let converted = if name == "CharToOemA" { crate::win32::unicode::ansi_to_oem(&text) } else { crate::win32::unicode::oem_to_ansi(&text) };
            let _ = write_cstr_at(memory, arg(1), &converted);
            ok(1)
        }
        // (The format and the buffer whole, #2028; the arguments a 64-bit
        // program's 8-byte slots, its strings whole, #2063; %p and the
        // size prefixes as Windows formats them, #2075.)
        "wsprintfA" => {
            let format = read_cstr_at(memory, arg(1));
            let slots: Vec<u64> = (2..args.len()).map(arg).collect();
            let x64 = memory.ptr_size() == 8;
            let text = crate::win32::controls::format_wsprintf_slots(memory, &format, &slots, None, false, x64);
            let _ = write_cstr_at(memory, arg(0), &text);
            Some(ApiOutcome::new(text.len() as u32, 0))
        }
        "wvsprintfA" => {
            let format = read_cstr_at(memory, arg(1));
            let x64 = memory.ptr_size() == 8;
            let text = crate::win32::controls::format_wsprintf_slots(memory, &format, &[], Some(arg(2)), false, x64);
            let _ = write_cstr_at(memory, arg(0), &text);
            ok(text.len() as u32)
        }

        // ── Scroll bars ──
        "SetScrollRange" | "SetScrollPos" | "GetScrollPos" | "GetScrollRange" | "ShowScrollBar"
        | "EnableScrollBar" | "SetScrollInfo" | "GetScrollInfo" => {
            scroll_api(ctx, memory, name, args, count)
        }

        // ── DDE / MDI ──
        "UnpackDDElParam" => {
            // (The outs are UINT_PTRs, at their whole addresses, #2028.)
            // The two values where the message has them (`ddepack`,
            // #2261): FALSE and zeros for a packed one without its block.
            let ptr = memory.ptr_size() as u64;
            let values = super::ddepack::unpack(memory, args[0], arg(1));
            let (low, high) = values.unwrap_or((0, 0));
            for (at, value) in [(arg(2), low), (arg(3), high)] {
                if at != 0 {
                    let _ = if ptr == 8 { memory.write_u64_at(at, value) } else { memory.write_u32_at(at, value as u32) };
                }
            }
            ok(u32::from(values.is_some()))
        }
        "ReuseDDElParam" => {
            let lparam = super::ddepack::reuse(ctx, memory, arg(0), args[1], args[2], arg(3), arg(4));
            ok(crate::win32::x64::give_back(ctx, lparam))
        }
        "TranslateMDISysAccel" => ok(super::mdi::translate_sys_accel(ctx, memory, args[0], arg(1))),
        "ScrollChildren" => {
            super::mdi_scroll::scroll_children(ctx, memory, args[0], args[1], args[2]);
            ok(0)
        }
        "TileWindows" | "CascadeWindows" | "TileChildWindows" | "CascadeChildWindows" | "ArrangeIconicWindows" => super::arrange::dispatch(ctx, memory, name, args).and_then(ok),
        "CopyAcceleratorTableA" => crate::win32::menu::dispatch(ctx, memory, name, args, count),
        _ => None,
    }
}
