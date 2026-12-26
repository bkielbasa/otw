//! Program arguments and the environment: the command line split, `argv`,
//! `environ` and `getenv_s`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Program arguments ────────────────────────────────────────────────────

/// Split a command line as the C library does
/// ([`c_arguments`](crate::kernel::image::c_arguments)).
pub fn split_command_line(line: &[u16]) -> Vec<Vec<u16>> {
    crate::kernel::image::c_arguments(line)
}

/// The command line whole; the narrow `argv` is its code-page form (#726).
pub(super) fn command_line(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u16> {
    crate::win32::command_line_wide(ctx, memory)
}

/// Set (`statics`) while the arguments are to have their wildcards
/// expanded.
const EXPANDED: &str = "argv expanded";

/// `_configure_narrow_argv(2)`, `__getmainargs(.., 1, ..)`: the arguments
/// are made anew with their wildcards expanded (or, `expand` false, as
/// they were typed).
pub(super) fn expand_arguments(ctx: &ApiContext, expand: bool) {
    state(ctx, |s| {
        if s.statics.contains_key(EXPANDED) == expand {
            return;
        }
        for key in ["argv", "wargv", "argc"] {
            s.statics.remove(key);
        }
        if expand {
            s.statics.insert(EXPANDED.into(), 1);
        } else {
            s.statics.remove(EXPANDED);
        }
    });
}

/// The files and folders `pattern` names, but "." and "..", by name
/// whatever its case.
fn matches(ctx: &ApiContext, memory: &mut dyn GuestMemory, pattern: &[u16]) -> Vec<Vec<u16>> {
    // WIN32_FIND_DATAW, and where its name is.
    const DATA: u32 = 592;
    const NAME: u32 = 44;
    let kernel32 = |memory: &mut dyn GuestMemory, function: &str, args: &[u32]| {
        let import = crate::kernel::pe::ImportName::ByName(function.into());
        let whole: Vec<u64> = args.iter().map(|&value| u64::from(value)).collect();
        crate::win32::x64::as_call(ctx, &whole, || {
            crate::win32::dispatch_forwarded(ctx, memory, "KERNEL32.dll", &import, args, 0).map_or(0, |o| o.value)
        })
    };
    let text = alloc(ctx, pattern.len() as u64 * 2 + 2);
    let data = alloc(ctx, u64::from(DATA));
    if text == 0 || data == 0 {
        return Vec::new();
    }
    put_w(memory, text, pattern);
    let error = ctx.shared.borrow().last_error;
    let mut found = Vec::new();
    let search = kernel32(memory, "FindFirstFileW", &[text, data]);
    if search != u32::MAX {
        loop {
            let name = wstr(memory, u64::from(data + NAME));
            if name != [u16::from(b'.')] && name != [u16::from(b'.'); 2] {
                found.push(name);
            }
            if kernel32(memory, "FindNextFileW", &[search, data]) == 0 {
                break;
            }
        }
        kernel32(memory, "FindClose", &[search]);
    }
    ctx.shared.borrow_mut().last_error = error;
    release(ctx, text);
    release(ctx, data);
    found.sort_by_key(|name| String::from_utf16_lossy(name).to_lowercase());
    found
}

/// The arguments with their wildcards expanded (#2329), as Windows'
/// runtimes do it (testdata/crt2329-windows-x64.txt, `wildchild`): an
/// argument after the program's with `*` or `?` in it, quoted or not,
/// becomes the files and folders it names, each after what the argument
/// has up to its last `\` or `/` as it was typed; one that names nothing
/// stays as it is.
fn expanded(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: Vec<Vec<u16>>) -> Vec<Vec<u16>> {
    let wild = |unit: &u16| *unit == u16::from(b'*') || *unit == u16::from(b'?');
    let mut all = Vec::new();
    for (index, arg) in args.into_iter().enumerate() {
        if index == 0 || !arg.iter().any(wild) {
            all.push(arg);
            continue;
        }
        let names = matches(ctx, memory, &arg);
        if names.is_empty() {
            all.push(arg);
            continue;
        }
        let folder = arg.iter().rposition(|&unit| [b'\\', b'/', b':'].contains(&(unit as u8)) && unit < 0x80).map_or(0, |at| at + 1);
        all.extend(names.into_iter().map(|name| arg[..folder].iter().copied().chain(name).collect()));
    }
    all
}

/// argv (and argc) in guest memory, wide or narrow.
pub(super) fn argv(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> (u32, u32) {
    let key = if wide { "wargv" } else { "argv" };
    if let Some(va) = state(ctx, |s| s.statics.get(key).copied()) {
        let count = state(ctx, |s| s.statics.get("argc").copied()).unwrap_or(0);
        return (va, count);
    }
    let line = command_line(ctx, memory);
    let mut args = split_command_line(&line);
    if state(ctx, |s| s.statics.contains_key(EXPANDED)) {
        args = expanded(ctx, memory, args);
    }
    let size = memory.ptr_size();
    let table = alloc(ctx, (args.len() as u64 + 1) * size as u64);
    for (index, arg) in args.iter().enumerate() {
        let text = if wide {
            let va = alloc(ctx, arg.len() as u64 * 2 + 2);
            put_w(memory, va, arg);
            va
        } else {
            // (In the code page, best fits as GetCommandLineA's, #777.)
            let bytes = unicode::wide_to_cp(unicode::ACP, arg);
            let va = alloc(ctx, bytes.len() as u64 + 1);
            put_c(memory, va, &bytes);
            va
        };
        let _ = memory.write_ptr(table + index as u32 * size, text as u64);
    }
    let _ = memory.write_ptr(table + args.len() as u32 * size, 0);
    state(ctx, |s| {
        s.statics.insert(key.into(), table);
        s.statics.insert("argc".into(), args.len() as u32);
    });
    (table, args.len() as u32)
}

/// The environment as the C library hands it to `main` (`_environ`,
/// `__wgetmainargs`): `NAME=value` strings of the process's variables at
/// start-up, then NULL. MinGW programs (Git) take their whole environment
/// from it.
pub(super) fn environment(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> u32 {
    environ::list(ctx, memory, wide)
}
