//! Windows hooks: SetWindowsHookEx's hooks called around messages.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const WH_GETMESSAGE: i32 = 3;

/// The most extra bytes OTW keeps for a window class.
pub(super) const MAX_CLASS_EXTRA: u32 = 0x1000;

/// Read, and with `new` replace, `width` bytes (4 or 8) of the extra bytes
/// of `hwnd`'s class at byte offset `index` (#308): the previous value. None
/// for no such window (ERROR_INVALID_WINDOW_HANDLE) or bytes past the
/// class's `cbClsExtra` (ERROR_INVALID_INDEX), as Windows fails then.
pub fn class_extra(ctx: &ApiContext, hwnd: u32, index: u32, width: usize, new: Option<u64>) -> Option<u64> {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let Some(name) = shared.gui.window(hwnd).map(|w| w.class.clone()) else {
        shared.last_error = 1400;
        return None;
    };
    let at = index as usize;
    let slot = shared.gui.classes.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&name)).and_then(|c| c.extra.get_mut(at..at + width));
    let Some(slot) = slot else {
        shared.last_error = 1413;
        return None;
    };
    let mut bytes = [0u8; 8];
    bytes[..width].copy_from_slice(slot);
    if let Some(new) = new {
        slot.copy_from_slice(&new.to_le_bytes()[..width]);
    }
    Some(u64::from_le_bytes(bytes))
}

/// Whether the calling thread has a hook of `kind` (its own or one for
/// every thread): a cheap look before a hook's structure is made (#793).
pub fn hooked(ctx: &ApiContext, memory: &dyn GuestMemory, kind: i32) -> bool {
    let shared = ctx.shared.borrow();
    let hooks = &shared.gui.hooks;
    !hooks.is_empty() && {
        let thread = memory.current_thread();
        hooks.iter().any(|h| h.kind == kind && h.proc_va != 0 && (h.thread == 0 || h.thread == thread))
    }
}

/// How deep hooks may be called inside each other on a thread (Windows
/// stops somewhere about there; Wine at 25).
const HOOK_DEPTH: usize = 25;

/// Call the hook chain of `kind` starting after `after` (0 = from the top).
/// Each hook gets its structures in its own form (#793): a Unicode one
/// (SetWindowsHookExW) a CBT_CREATEWNDW and a message's text in UTF-16, an
/// ANSI one the ANSI form with a W caller's text as its best fit (#788).
/// wParam and lParam whole: a 64-bit program's MSG (WH_GETMESSAGE,
/// WH_MSGFILTER) or its own structure handed to CallNextHookEx may be
/// above 4 GiB (#2062).
#[allow(clippy::too_many_arguments)]
fn call_hooks_from(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    kind: i32,
    after: u32,
    code: u32,
    wparam: u64,
    lparam: u64,
) -> Option<u32> {
    let thread = memory.current_thread();
    let hook = {
        let shared = ctx.shared.borrow();
        if shared.gui.running_hooks.iter().filter(|r| r.thread == thread).count() >= HOOK_DEPTH {
            return None;
        }
        // A hook set for one thread sees only that thread's calls; one
        // unhooked while it runs (no procedure) is passed over. A
        // low-level one is called on the thread that set it (#803).
        let low_level = matches!(kind, crate::win32::llhook::WH_KEYBOARD_LL | crate::win32::llhook::WH_MOUSE_LL);
        let hooks: Vec<GuestHook> = shared
            .gui
            .hooks
            .iter()
            .rev()
            .filter(|h| h.kind == kind && if low_level { h.owner == thread } else { h.thread == 0 || h.thread == thread })
            .copied()
            .collect();
        let start = if after == 0 {
            0
        } else {
            hooks
                .iter()
                .position(|h| h.handle == after)
                .map(|p| p + 1)
                .unwrap_or(hooks.len())
        };
        hooks[start..].iter().find(|h| h.proc_va != 0).copied()
    };
    let hook = hook?;
    let unicode = crate::win32::unicode::is_unicode_proc(ctx, hook.proc_va);
    if std::env::var_os("OTW_TRACE_HOOKS").is_some() {
        eprintln!("[hook] call {kind} {} code={code} w={wparam:#x} l={lparam:#x} proc={:#x}", if unicode { "W" } else { "A" }, hook.proc_va);
    }
    let running = crate::win32::RunningHook { thread, handle: hook.handle, kind, handed: lparam, original: lparam };
    ctx.shared.borrow_mut().gui.running_hooks.push(running);
    let call = |memory: &mut dyn GuestMemory, lparam: u64| {
        if lparam != running.original {
            if let Some(entry) = ctx.shared.borrow_mut().gui.running_hooks.iter_mut().rev().find(|r| r.thread == thread && r.handle == hook.handle) {
                entry.handed = lparam;
            }
        }
        if ctx.shared.borrow().x64 {
            return crate::win32::x64::call_hook(ctx, memory, hook.proc_va, code, wparam, lparam);
        }
        // (A 32-bit process's values fit.)
        memory.call_guest(hook.proc_va, &[code, wparam as u32, lparam as u32])
    };
    let result = if kind == WH_CBT && code == HCBT_CREATEWND && lparam != 0 {
        if unicode {
            crate::win32::unicode::with_wide_create(ctx, memory, lparam, call)
        } else {
            // An ANSI hook gets a W caller's window name in its best fit
            // (#788): CBT_CREATEWND's lpcs, whole.
            let cs = crate::win32::x64::View::new_at(memory, &crate::win32::x64::CBT_CREATEWND, lparam).get(memory, 0);
            crate::win32::unicode::with_program_names(ctx, memory, cs, |memory| call(memory, lparam))
        }
    } else if matches!(kind, WH_CALLWNDPROC | WH_CALLWNDPROCRET) && lparam != 0 {
        message_hook(ctx, memory, unicode, kind == WH_CALLWNDPROCRET, lparam, call)
    } else {
        call(memory, lparam)
    };
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    if let Some(index) = gui.running_hooks.iter().rposition(|r| r.thread == thread && r.handle == hook.handle) {
        gui.running_hooks.remove(index);
    }
    // Unhooked while it ran: gone once no thread is in it.
    if !gui.running_hooks.iter().any(|r| r.handle == hook.handle) {
        gui.hooks.retain(|h| h.handle != hook.handle || h.proc_va != 0);
    }
    result
}

/// Call the hook chain of `kind` from the top. `lparam` whole: a 64-bit
/// program's MSG may be above 4 GiB (#2062); the structures OTW makes
/// for a hook are in its scratch memory below 4 GiB, zero-extended.
pub(crate) fn call_hooks(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: i32, code: u32, wparam: u32, lparam: u64) -> Option<u32> {
    call_hooks_from(ctx, memory, kind, 0, code, u64::from(wparam), lparam)
}

/// A WH_CALLWNDPROC(RET) hook's call with the CWPSTRUCT (CWPRETSTRUCT
/// when `done`) at `cwp`, in the process's layout: handed as it is when
/// the hook's form of the message is the same, else a copy with the
/// message's text converted (`unicode::hook_message`). A message whose
/// wParam or lParam does not fit 32 bits (a 64-bit program's text above
/// 4 GiB) is handed as it is, whole (#2062): the text conversion takes
/// 32-bit addresses.
fn message_hook(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    unicode: bool,
    done: bool,
    cwp: u64,
    call: impl FnOnce(&mut dyn GuestMemory, u64) -> Option<u32>,
) -> Option<u32> {
    let layout = if done { crate::win32::x64::CWPRETSTRUCT } else { crate::win32::x64::CWPSTRUCT };
    let first = usize::from(done);
    let view = crate::win32::x64::View::new_at(memory, &layout, cwp);
    let (whole_l, whole_w) = (view.get(memory, first), view.get(memory, first + 1));
    if u32::try_from(whole_l).is_err() || u32::try_from(whole_w).is_err() {
        return call(memory, cwp);
    }
    let (lparam, wparam, msg, hwnd) = (whole_l as u32, whole_w as u32, view.get32(memory, first + 2), view.get32(memory, first + 3));
    let mut result = None;
    let mut call = Some(call);
    crate::win32::unicode::hook_message(ctx, memory, unicode, done, hwnd, msg, wparam, lparam, |memory, w, l| {
        let call = call.take().expect("called once");
        if (w, l) == (wparam, lparam) {
            result = call(memory, cwp);
            return 0;
        }
        let size = layout.size(memory.ptr_size() == 8);
        let copy = scratch(ctx, size);
        if copy == 0 {
            result = call(memory, cwp);
            return 0;
        }
        let bytes = memory.read_bytes_at(cwp, size as usize).unwrap_or_else(|| vec![0; size as usize]);
        let _ = memory.write_bytes(copy, &bytes);
        // (The copy is in OTW's scratch memory, below 4 GiB.)
        let copied = crate::win32::x64::View::new(memory, &layout, copy);
        if l != lparam {
            copied.set(memory, first, l);
        }
        if w != wparam {
            copied.set(memory, first + 1, w);
        }
        result = call(memory, u64::from(copy));
        free_scratch(ctx, copy);
        0
    });
    result
}

/// WH_CALLWNDPROC and WH_CALLWNDPROCRET hooks around a message sent to
/// `hwnd`'s procedure (`deliver`) (#793): a CWPSTRUCT before and a
/// CWPRETSTRUCT with the result after, for each SendMessage, OTW's own
/// included, and not for a message dispatched from the queue. 64-bit
/// values whole. The hooks' wParam is 1 for a message another thread
/// sent (`foreign`) and 0 for the thread's own: the opposite of what
/// Microsoft's documentation says, as measured on Windows Server 2025
/// and 2022 (WCTOMB.EXE's cwp-sent-here and cwp-other-thread-wparam,
/// windows-oracle runs 50305170450 and 50307884638; #825).
#[allow(clippy::too_many_arguments)]
pub(super) fn send_hooked(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    foreign: bool,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
    deliver: impl FnOnce(&mut dyn GuestMemory) -> u32,
) -> u32 {
    let (whole_w, whole_l) = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam);
    let before = hooked(ctx, memory, WH_CALLWNDPROC);
    if before {
        let cwp = scratch(ctx, 64);
        if cwp != 0 {
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::CWPSTRUCT, cwp);
            view.set_wide(memory, 0, whole_l);
            view.set_wide(memory, 1, whole_w);
            view.set(memory, 2, msg);
            view.set(memory, 3, hwnd);
            call_hooks(ctx, memory, WH_CALLWNDPROC, HC_ACTION, u32::from(foreign), u64::from(cwp));
            free_scratch(ctx, cwp);
        }
    }
    let result = deliver(memory);
    if hooked(ctx, memory, WH_CALLWNDPROCRET) {
        let ret = scratch(ctx, 64);
        if ret != 0 {
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::CWPRETSTRUCT, ret);
            view.set_wide(memory, 0, crate::win32::x64::whole(ctx, result));
            view.set_wide(memory, 1, whole_l);
            view.set_wide(memory, 2, whole_w);
            view.set(memory, 3, msg);
            view.set(memory, 4, hwnd);
            call_hooks(ctx, memory, WH_CALLWNDPROCRET, HC_ACTION, u32::from(foreign), u64::from(ret));
            free_scratch(ctx, ret);
        }
    }
    result
}

/// Why SetWindowsHookEx refuses a hook of `kind` with procedure `proc`
/// for `thread` (0: every thread) with `module`, called on thread
/// `current`: the error, as Windows gives it (Server 2025
/// 10.0.26100.34034: WCTOMB.EXE in the windows-oracle runs 50307884638
/// and 50309333321, #825, and scripts/windows-oracle/hookmod.c with its
/// hook DLL in runs 50318464717 and 50319092095, 64-bit and 32-bit, #835;
/// each kind of hook from WH_MSGFILTER to WH_MOUSE_LL but the journal
/// ones). The first that holds:
/// - a module handle that is no loaded module's (one loaded as a data
///   file, a number): ERROR_MOD_NOT_FOUND, whatever the rest;
/// - a kind there is not (below WH_MSGFILTER, above WH_MOUSE_LL; 8 is
///   taken): ERROR_INVALID_HOOK_FILTER (measured only against the
///   module's error, which comes first);
/// - a thread there is not: ERROR_INVALID_PARAMETER;
/// - no procedure: ERROR_INVALID_FILTER_PROC;
/// - for one thread (the calling one or another), WH_SYSMSGFILTER and
///   the low-level ones, which are for every thread only:
///   ERROR_GLOBAL_ONLY_HOOK; the others are made with any module or none;
/// - for every thread, any other kind than the low-level ones (called in
///   the thread that set them) with no module or with the program's own
///   EXE: ERROR_HOOK_NEEDS_HMOD. Its procedure is to run in other
///   programs, so its module must be a DLL: any loaded one is taken (the
///   hook DLL, USER32), wherever the procedure is. The program's EXE is
///   refused however it is linked (with relocations or at a fixed base).
pub(super) fn hook_refused(ctx: &ApiContext, kind: i32, proc: u32, module: u32, thread: u32, current: u32) -> Option<u32> {
    const WH_SYSMSGFILTER: i32 = 6;
    const ERROR_INVALID_PARAMETER: u32 = 87;
    const ERROR_MOD_NOT_FOUND: u32 = 126;
    const ERROR_INVALID_HOOK_FILTER: u32 = 1426;
    const ERROR_INVALID_FILTER_PROC: u32 = 1427;
    const ERROR_HOOK_NEEDS_HMOD: u32 = 1428;
    const ERROR_GLOBAL_ONLY_HOOK: u32 = 1429;
    let low_level = matches!(kind, crate::win32::llhook::WH_KEYBOARD_LL | crate::win32::llhook::WH_MOUSE_LL);
    let own_exe = module != 0 && module == ctx.image_base;
    let loaded = own_exe
        || ctx.modules.borrow().iter().any(|m| m.image_base == module)
        || crate::win32::kernel32::process_module_name(ctx, module).is_some();
    if module != 0 && !loaded {
        return Some(ERROR_MOD_NOT_FOUND);
    }
    if !(-1..=crate::win32::llhook::WH_MOUSE_LL).contains(&kind) {
        return Some(ERROR_INVALID_HOOK_FILTER);
    }
    if no_such_thread(ctx, thread, current) {
        return Some(ERROR_INVALID_PARAMETER);
    }
    if proc == 0 {
        return Some(ERROR_INVALID_FILTER_PROC);
    }
    if thread != 0 {
        return (low_level || kind == WH_SYSMSGFILTER).then_some(ERROR_GLOBAL_ONLY_HOOK);
    }
    (!low_level && (module == 0 || own_exe)).then_some(ERROR_HOOK_NEEDS_HMOD)
}

/// Whether `thread` names no thread that runs (#873): one that ended, or
/// an id no thread ever had (0 is the calling thread, `current`). What
/// the calls that take a thread id answer for one, as measured on Windows
/// (scripts/windows-oracle/threadend.c, "calls that name a thread"; the
/// same for a thread that ended and an id that never was):
/// EnumThreadWindows TRUE, no window, ERROR_INVALID_PARAMETER;
/// GetGUIThreadInfo, AttachThreadInput and SetWindowsHookEx FALSE with
/// ERROR_INVALID_PARAMETER; PostThreadMessage FALSE with
/// ERROR_INVALID_THREAD_ID; GetKeyboardLayout and GetThreadDesktop 0, the
/// last error left as it was.
///
/// And the same for a thread that runs but has made no USER call (#879:
/// the file's "a running thread that made no USER call" lines): it has
/// no message queue, so there is nothing to post to, attach, hook or ask
/// about. A thread makes its first such call in [`made_call`].
pub fn no_such_thread(ctx: &ApiContext, thread: u32, current: u32) -> bool {
    if thread == 0 || thread == current {
        return false;
    }
    if crate::win32::tid::made_no_user_call(thread) {
        // (But not a thread that has a window, however it came by it.)
        return !ctx.shared.borrow().gui.windows.iter().any(|window| window.thread == thread);
    }
    !crate::win32::tid::alive(thread) && !crate::win32::sync::thread_exists(ctx, thread)
}

/// `thread` calls `name` of `dll`: with its first call into USER or GDI
/// it becomes a GUI thread (`tid::became_gui`), as on Windows, where a
/// thread gets its message queue with its first call into win32k
/// (PeekMessage, GetMessage, CreateWindow, IsGUIThread(TRUE), ...).
/// Calls that never get there do not make it one: the DLLs without
/// windows ([`PLAIN_DLLS`]) and USER32's plain user-mode code (text and
/// rectangle helpers). Any other DLL's call counts, for what it does
/// with windows underneath (COM's apartments, common controls, dialogs):
/// better a thread taken for a GUI thread a call early than a message
/// refused to one that has a queue.
pub fn made_call(ctx: &ApiContext, thread: u32, dll: &str, name: &ImportName) {
    // (The last thread marked: most calls are the same thread's again.)
    if ctx.shared.borrow().gui.gui_thread_seen == thread || !makes_gui_thread(dll, name) {
        return;
    }
    crate::win32::tid::became_gui(thread);
    ctx.shared.borrow_mut().gui.gui_thread_seen = thread;
}

/// DLLs whose calls never reach USER or GDI (lower case, without `.dll`;
/// a name that starts with one of the prefixes).
const PLAIN_DLLS: [&str; 15] = [
    "kernel32", "kernelbase", "ntdll", "advapi32", "msvcrt", "msvcr", "msvcp", "vcruntime", "ucrtbase", "api-ms-win-crt", "api-ms-win-core", "ws2_32", "wsock32", "bcrypt", "version",
];

/// Whether a call of `name` in `dll` gives its thread a message queue
/// ([`made_call`]).
pub fn makes_gui_thread(dll: &str, name: &ImportName) -> bool {
    let dll = crate::win32::AsciiLower::new(dll);
    let dll = dll.as_str();
    if PLAIN_DLLS.iter().any(|plain| dll.starts_with(plain)) {
        return false;
    }
    if dll != "user32.dll" && dll != "user32" {
        return true;
    }
    // USER32's code that stays in user mode.
    !name.as_str().is_some_and(|name| {
        ["wsprintf", "wvsprintf", "Char", "IsChar", "LoadString", "OemTo"].iter().any(|prefix| name.starts_with(prefix))
            || matches!(name, "SetRect" | "SetRectEmpty" | "CopyRect" | "InflateRect" | "OffsetRect" | "IntersectRect" | "UnionRect" | "SubtractRect" | "IsRectEmpty" | "EqualRect" | "PtInRect")
    })
}

/// Whether the calling thread's WH_CBT hooks refuse `code` (one returned
/// nonzero), as Windows asks them before HCBT_ACTIVATE, HCBT_SETFOCUS,
/// HCBT_MINMAX, HCBT_SYSCOMMAND and HCBT_DESTROYWND (#793).
pub fn cbt_refuses(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, wparam: u32, lparam: u32) -> bool {
    hooked(ctx, memory, WH_CBT) && call_hooks(ctx, memory, WH_CBT, code, wparam, u64::from(lparam)).is_some_and(|r| r != 0)
}

/// CallNextHookEx(hook, code, wParam, lParam): the hooks after the one
/// the calling thread is in, as Windows goes on (it ignores `hook`; OTW
/// takes it only outside any hook). The structure the chain started with
/// goes on when the hook hands on the copy it was given in its own form,
/// what it changed in a CBT_CREATEWNDW copied over first (#793). A
/// message's text (WH_CALLWNDPROC, WH_CALLWNDPROCRET) is converted along
/// the chain, as Windows converts it: after an ANSI hook, the next hooks
/// get what the code page kept of a W sender's text (a Unicode hook
/// after it Żółw as "Zólw" in UTF-16), while a Unicode hook first gets
/// it whole and the window always does. Measured on Windows Server 2025
/// (10.0.26100.34034, WCTOMB.EXE's cwp-a-first-* and cwp-w-first-* lines,
/// windows-oracle run 50307884638; cwp-w-settext the same on Server
/// 2022, run 50303745427), #825. A 64-bit program's wParam and lParam
/// whole (#2062).
pub(super) fn call_next_hook(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Option<u32> {
    let code = args[1];
    let (wparam, lparam) = (crate::win32::x64::whole_arg(ctx, args, 2), crate::win32::x64::whole_arg(ctx, args, 3));
    let thread = memory.current_thread();
    let current = ctx.shared.borrow().gui.running_hooks.iter().rev().find(|r| r.thread == thread).copied();
    let Some(current) = current else {
        let kind = ctx.shared.borrow().gui.hooks.iter().find(|h| h.handle == args[0]).map(|h| h.kind)?;
        return call_hooks_from(ctx, memory, kind, args[0], code, wparam, lparam);
    };
    // A low-level chain is one across threads and processes (#815): past
    // the thread's last hook, the next thread's are asked, and their
    // answer is this call's.
    if matches!(current.kind, crate::win32::llhook::WH_KEYBOARD_LL | crate::win32::llhook::WH_MOUSE_LL) {
        return call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, lparam)
            .or_else(|| crate::win32::llhook::hand_on(ctx, memory, current.kind, wparam as u32, lparam));
    }
    if lparam == 0 || lparam != current.handed || current.handed == current.original {
        return call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, lparam);
    }
    let text = match current.kind {
        WH_CALLWNDPROC => Some((crate::win32::x64::CWPSTRUCT, 0)),
        WH_CALLWNDPROCRET => Some((crate::win32::x64::CWPRETSTRUCT, 1)),
        _ => None,
    };
    if let Some((layout, index)) = text {
        let handed = crate::win32::x64::View::new_at(memory, &layout, current.handed).get(memory, index);
        let original = crate::win32::x64::View::new_at(memory, &layout, current.original).get(memory, index);
        let ansi = {
            let shared = ctx.shared.borrow();
            shared.gui.hooks.iter().find(|h| h.handle == current.handle).is_some_and(|h| h.proc_va != 0 && !shared.gui.unicode_procs.contains(&h.proc_va))
        };
        if ansi && handed != original {
            // An ANSI hook hands on the text it was given, in the code
            // page: that is all the hooks after it get.
            return crate::win32::unicode::with_text_alone(ctx, || call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, current.handed));
        }
        return call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, current.original);
    }
    let create = current.kind == WH_CBT && code == HCBT_CREATEWND;
    if create {
        crate::win32::unicode::create_fields_back(memory, current.handed, current.original);
    }
    let result = call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, current.original);
    if create {
        crate::win32::unicode::create_fields_back(memory, current.original, current.handed);
    }
    result
}

pub(super) const WH_CBT: i32 = 5;
pub(super) const WH_CALLWNDPROC: i32 = 4;
pub(super) const WH_CALLWNDPROCRET: i32 = 12;
pub(super) const HC_ACTION: u32 = 0;
pub(super) const HCBT_MINMAX: u32 = 1;
pub(super) const HCBT_CREATEWND: u32 = 3;
pub(super) const HCBT_DESTROYWND: u32 = 4;
pub(super) const HCBT_ACTIVATE: u32 = 5;
pub(super) const HCBT_SYSCOMMAND: u32 = 8;
pub(super) const HCBT_SETFOCUS: u32 = 9;
