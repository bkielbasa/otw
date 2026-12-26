//! SHELL32's first functions.

#[allow(unused_imports)]

use crate::platform as std;

#[allow(unused_imports)]

use crate::platform::prelude::*;
use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DragFinish" => 1,
        "DragAcceptFiles" => 2,
        "DragQueryFileA" => 4,
        "ShellAboutA" => 4,
        "ShellExecuteA" => 6,
        "Shell_NotifyIcon" | "Shell_NotifyIconA" => 2,
        _ => return None,
    })
}

pub(super) fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
) -> Option<ApiOutcome> {
    let name = name_of(name)?;
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let value = match name {
        "Shell_NotifyIcon" | "Shell_NotifyIconA" => crate::win32::notifyicon::shell_notify_icon(ctx, memory, args[0], crate::win32::x64::whole_arg(ctx, args, 1), false),
        // (The buffer whole, #2028.)
        "DragQueryFileA" => crate::win32::clipboard::drag_query_file_at(ctx, memory, args[0], args[1], crate::win32::x64::whole_arg(ctx, args, 2), args[3], false),
        "DragAcceptFiles" => {
            crate::win32::clipboard::drag_accept_files(ctx, args[0], args[1] != 0);
            0
        }
        "DragFinish" => {
            if args[0] != 0 {
                ctx.shared.borrow_mut().heap.global_free(args[0]);
            }
            0
        }
        "ShellAboutA" => 0,
        "ShellExecuteA" => {
            // (hwnd, verb, file, parameters, directory, show): programs
            // start (asking to elevate them when they need it, or the
            // verb is "runas"); other files have nothing to open them.
            // (The texts whole: a 64-bit program's may be above 4 GiB,
            // #2028.)
            let read = |memory: &mut dyn GuestMemory, index: usize| match crate::win32::x64::whole_arg(ctx, args, index) {
                0 => Vec::new(),
                va => crate::win32::read_cstr_at(memory, va),
            };
            let (verb, file, parameters, directory) = (read(memory, 1), read(memory, 2), read(memory, 3), read(memory, 4));
            // (The file and the folder: paths, from the code page, #706.)
            let (file, directory) = (crate::win32::crt::path_in(ctx, memory, file), crate::win32::crt::path_in(ctx, memory, directory));
            // (The parameters as the child's command line is kept: UTF-8, #726.)
            let parameters = crate::win32::crt::path_in(ctx, memory, parameters);
            // A shortcut: its target, with its arguments and folder (#1820).
            // (And its show command, #1829, and its path, #1845.)
            let (file, parameters, directory, show, link) = crate::win32::lnk::for_shell_execute(ctx, file, parameters, directory, args[5]);
            if crate::win32::explorer::shell_execute(ctx, &verb, &file, &directory) {
                // A folder: the shell's folder window (#122).
                return Some(ApiOutcome::new(42, count));
            }
            // A document: the program associated with it opens it.
            let (opened, parameters) = crate::win32::assoc::for_shell_execute(ctx, &verb, &file, &parameters, &directory);
            // A picture no program that is there opens: the shell's picture
            // viewer (#1031). Explorer, Task Manager: the shell (#2400).
            if crate::win32::explorer::open_picture(ctx, &verb, &file, &directory, &opened) || crate::win32::explorer::open_shell_program(ctx, &verb, &file, &directory, &opened, &parameters) {
                return Some(ApiOutcome::new(42, count));
            }
            let file = opened;
            let opens = verb.is_empty() || verb.eq_ignore_ascii_case(b"open") || verb.eq_ignore_ascii_case(b"runas");
            if opens && crate::win32::sync::is_program(&file) {
                let started = crate::win32::sync::shell_start(ctx, memory, &verb, &file, &parameters, &directory, show, link);
                let (value, error) = crate::win32::security::elevation::shell_execute_result(started.map(|_| ()));
                if error != 0 {
                    ctx.shared.borrow_mut().last_error = error;
                }
                value
            } else if crate::win32::explorer::offer_url_choice(ctx, &verb, &file) {
                // The shell asks which registered program opens it (#593).
                42
            } else if crate::win32::assoc::unopened_url(&file) {
                ctx.shared.borrow_mut().last_error = 1155; // ERROR_NO_ASSOCIATION
                31 // SE_ERR_NOASSOC
            } else {
                42
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod high_tests;
