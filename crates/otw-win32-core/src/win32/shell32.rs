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
        "FindExecutableA" | "FindExecutableW" => 3,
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
            // (hwnd, verb, file, parameters, directory, show)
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
            let file = (crate::win32::x64::whole_arg(ctx, args, 2) != 0).then_some(file);
            let call = crate::win32::shellexec::Call { verb, file, parameters, directory, show: args[5], owner: args[0], tells: false };
            crate::win32::shellexec::execute(ctx, memory, &call).value
        }
        // (file, directory, the program's path: MAX_PATH characters)
        "FindExecutableA" | "FindExecutableW" => {
            let whole = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
            crate::win32::shellexec::find_executable_call(ctx, memory, (whole(0), whole(1), whole(2)), name.ends_with('W'))
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod high_tests;
