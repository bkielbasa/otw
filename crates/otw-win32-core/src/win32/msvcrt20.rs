//! MSVCRT20.DLL's functions.

#[allow(unused_imports)]

use crate::platform as std;

#[allow(unused_imports)]

use crate::platform::prelude::*;
use super::*;

/// All MSVC 2.x runtime exports are `cdecl`: callers pop their own stack.
/// This count is only how many words the thunk reads for the handler.
pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "rand" | "_purecall" | "?terminate@@YAXXZ" | "__p___argc" | "__p___argv"
        | "__p__acmdln" | "_adjust_fdiv" | "__p__commode" | "__p__fmode" | "_cexit" | "_c_exit" => 0,
        "abs" | "free" | "atoi" | "_mkdir" | "_exit" | "exit" | "_onexit" | "atexit" | "??3@YAXPAX@Z"
        | "??2@YAPAXI@Z" => 1,
        "_controlfp" | "_mbscmp" | "_mbsicmp" | "_stat" | "_XcptFilter"
        | "_CxxThrowException" => 2,
        "_getdcwd" | "_itoa" | "_except_handler3" | "__dllonexit" | "memcmp" | "memcpy"
        | "memset" | "strncpy" | "_mbsnbcmp" => 3,
        "__CxxFrameHandler" => 4,
        "__getmainargs" | "_initterm" | "_splitpath" => 5,
        _ => return crate::win32::crt::arg_count(name),
    })
}

fn ensure_globals(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> CrtGlobals {
    let current = ctx.shared.borrow().crt;
    if current.initialized {
        return current;
    }

    // The arguments split as the C run-time does (#756), each in the
    // code page.
    let line = crate::win32::command_line_wide(ctx, memory);
    let (globals, count) = {
        let mut shared = ctx.shared.borrow_mut();
        let narrow = |arg: &[u16]| crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, arg).into_iter().chain([0]).collect();
        let (argv, count) = crate::win32::msvcrt::argument_list(&mut shared, memory, &line, narrow);
        let globals = CrtGlobals {
            initialized: true,
            argc: shared.bump_alloc(4),
            argv_slot: shared.bump_alloc(4),
            argv,
            command_line: shared.bump_alloc(4),
            commode: shared.bump_alloc(4),
            fmode: shared.bump_alloc(4),
            rand_state: 1,
        };
        shared.crt = globals;
        (globals, count)
    };

    let _ = memory.write_u32(globals.argc, count);
    let _ = memory.write_u32(globals.argv_slot, globals.argv);
    let _ = memory.write_u32(globals.command_line, ctx.command_line_va);
    let _ = memory.write_u32(globals.commode, 0x4000);
    let _ = memory.write_u32(globals.fmode, 0x4000);
    globals
}

fn bounded_len(length: u32) -> usize {
    (length as usize).min(16 * 1024 * 1024)
}

fn parse_int(bytes: &[u8]) -> i32 {
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let negative = bytes.get(index) == Some(&b'-');
    if matches!(bytes.get(index), Some(b'+') | Some(b'-')) {
        index += 1;
    }
    let mut value = 0i32;
    let mut digits = 0;
    while let Some(byte) = bytes.get(index) {
        if !byte.is_ascii_digit() {
            break;
        }
        value = value
            .saturating_mul(10)
            .saturating_add(i32::from(byte - b'0'));
        index += 1;
        digits += 1;
    }
    if digits == 0 {
        0
    } else if negative {
        -value
    } else {
        value
    }
}

fn split_path(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    args: &[u32],
) -> ApiOutcome {
    let path = read_cstr(memory, args[0]);
    let colon = path.iter().position(|byte| *byte == b':');
    let drive_end = colon.map_or(0, |index| index + 1);
    let drive = if drive_end == 0 {
        &path[..0]
    } else {
        &path[..drive_end]
    };

    let remainder = &path[drive_end..];
    let separator = remainder
        .iter()
        .rposition(|byte| *byte == b'\\' || *byte == b'/');
    let (dir, name_ext) = match separator {
        Some(index) => (&remainder[..=index], &remainder[index + 1..]),
        None => (&remainder[..0], remainder),
    };
    let dot = name_ext.iter().rposition(|byte| *byte == b'.');
    let (name, extension) = match dot {
        Some(index) => (&name_ext[..index], &name_ext[index..]),
        None => (name_ext, &name_ext[..0]),
    };

    if args[1] != 0 {
        let _ = write_cstr(memory, args[1], drive);
    }
    if args[2] != 0 {
        let _ = write_cstr(memory, args[2], dir);
    }
    if args[3] != 0 {
        let _ = write_cstr(memory, args[3], name);
    }
    if args[4] != 0 {
        let _ = write_cstr(memory, args[4], extension);
    }
    let _ = ctx;
    ApiOutcome::cdecl(0)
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
    let globals = ensure_globals(ctx, memory);

    let outcome = match name {
        "__p___argc" => ApiOutcome::cdecl(globals.argc),
        "__p___argv" => ApiOutcome::cdecl(globals.argv_slot),
        "__p__acmdln" => ApiOutcome::cdecl(globals.command_line),
        "__p__commode" => ApiOutcome::cdecl(globals.commode),
        "__p__fmode" => ApiOutcome::cdecl(globals.fmode),
        "__getmainargs" => {
            let argc = memory.read_u32(globals.argc).unwrap_or(1);
            let _ = memory.write_u32(args[0], argc);
            let _ = memory.write_u32(args[1], globals.argv);
            let _ = memory.write_u32(args[2], 0);
            ApiOutcome::cdecl(0)
        }
        "_initterm" => {
            // Run C/C++ static initialisers in [begin, end).
            let (begin, end) = (args[0], args[1]);
            let mut slot = begin;
            while slot < end && end - begin < 0x10000 {
                let function = memory.read_u32(slot).unwrap_or(0);
                if function != 0 && function != u32::MAX {
                    memory.call_guest(function, &[]);
                    if memory.stopping() {
                        break;
                    }
                }
                slot += 4;
            }
            ApiOutcome::cdecl(0)
        }
        "_adjust_fdiv" => ApiOutcome::cdecl(0),
        "_controlfp" => ApiOutcome::cdecl(0x8001_F01F),
        // (The table the UCRT's `_crt_atexit` has, #2656.)
        "_onexit" => ApiOutcome::cdecl(ucrt::msvcrt_onexit(ctx, args[0].into()) as u32),
        // 0 is success.
        "atexit" => ApiOutcome::cdecl(if ucrt::msvcrt_onexit(ctx, args[0].into()) == 0 { u32::MAX } else { 0 }),
        "__dllonexit" => ApiOutcome::cdecl(ucrt::dllonexit(ctx, memory, args[0].into(), args[1].into(), args[2].into()) as u32),
        "?terminate@@YAXXZ" | "_purecall" => {
            eprintln!("[crt] {name} called; terminating");
            ApiOutcome {
                wide: None,
                value: 0,
                arg_count: 0,
                exit_code: Some(3),
            }
        }

        // (MSVCRT's streams are the UCRT's: their buffers, #999.)
        "exit" | "_exit" => ucrt::msvcrt_leave(ctx, memory, name, args[0], 0),
        "_cexit" | "_c_exit" => ucrt::msvcrt_leave(ctx, memory, name, 0, 0),

        "abs" => ApiOutcome::cdecl((args[0] as i32).unsigned_abs()),
        "rand" => {
            let value = {
                let mut shared = ctx.shared.borrow_mut();
                shared.crt.rand_state = shared
                    .crt
                    .rand_state
                    .wrapping_mul(2_140_131)
                    .wrapping_add(2_531_011);
                (shared.crt.rand_state >> 16) & 0x7FFF
            };
            ApiOutcome::cdecl(value)
        }
        "atoi" => {
            let text = read_cstr(memory, args[0]);
            ApiOutcome::cdecl(parse_int(&text) as u32)
        }
        "_itoa" => {
            let radix = if args[2] == 0 { 10 } else { args[2] } as u32;
            let value = args[0] as i32;
            let negative = value < 0 && radix == 10;
            let mut magnitude = if negative {
                -(value as i64)
            } else {
                i64::from(value)
            } as u64;
            let mut digits = Vec::new();
            if magnitude == 0 {
                digits.push(b'0');
            }
            while magnitude != 0 {
                let digit = (magnitude % u64::from(radix)) as u8;
                digits.push(if digit < 10 {
                    b'0' + digit
                } else {
                    b'a' + digit - 10
                });
                magnitude /= u64::from(radix);
            }
            if negative {
                digits.push(b'-');
            }
            digits.reverse();
            let _ = write_cstr(memory, args[1], &digits);
            ApiOutcome::cdecl(args[1])
        }

        // (The addresses whole, as everywhere a 64-bit program's may be
        // above 4 GiB, #2007.)
        "memcpy" => {
            let length = bounded_len(args[2]);
            let (to, from) = (x64::whole_arg(ctx, args, 0), x64::whole_arg(ctx, args, 1));
            if let Some(bytes) = memory.read_bytes_at(from, length) {
                let _ = memory.write_bytes_at(to, &bytes);
            }
            ApiOutcome::cdecl(args[0])
        }
        "memset" => {
            let length = bounded_len(args[2]);
            let bytes = vec![args[1] as u8; length];
            let _ = memory.write_bytes(args[0], &bytes);
            ApiOutcome::cdecl(args[0])
        }
        "memcmp" => {
            let length = bounded_len(args[2]);
            let left = memory.read_bytes_at(x64::whole_arg(ctx, args, 0), length).unwrap_or_default();
            let right = memory.read_bytes_at(x64::whole_arg(ctx, args, 1), length).unwrap_or_default();
            let mut result = 0i32;
            for index in 0..length.max(left.len()).max(right.len()) {
                let a = left.get(index).copied().unwrap_or(0);
                let b = right.get(index).copied().unwrap_or(0);
                if a != b {
                    result = i32::from(a) - i32::from(b);
                    break;
                }
            }
            ApiOutcome::cdecl(result as u32)
        }
        "strncpy" => {
            let limit = bounded_len(args[2]);
            let source = read_cstr(memory, args[1]);
            let mut copy = source;
            copy.truncate(limit);
            copy.resize(limit, 0);
            let _ = memory.write_bytes(args[0], &copy);
            ApiOutcome::cdecl(args[0])
        }
        "_mbscmp" => {
            let left = read_cstr(memory, args[0]);
            let right = read_cstr(memory, args[1]);
            ApiOutcome::cdecl(cstr_cmp(&left, &right) as u32)
        }
        "_mbsicmp" => {
            let left = read_cstr(memory, args[0]).to_ascii_lowercase();
            let right = read_cstr(memory, args[1]).to_ascii_lowercase();
            ApiOutcome::cdecl(cstr_cmp(&left, &right) as u32)
        }

        "_mkdir" => ApiOutcome::cdecl(0),
        // (path, struct _stat): a 32-bit time and size (#789).
        "_stat" => match crate::win32::ucrt::x86::call(ctx, memory, "_stat32", args) {
            Some(outcome) => ApiOutcome { arg_count: 0, ..outcome },
            None => ApiOutcome::cdecl(u32::MAX),
        },
        "_getdcwd" => {
            // (drive, buffer, size): 0 the current drive's, else that
            // drive's own current directory (#1586).
            let dirs = crate::win32::crt::CurrentDirs::of(ctx);
            let text = if args[0] == 0 || args[0] > 26 { ctx.shared.borrow().current_dir.clone() } else { dirs.of_drive(b'A' + args[0] as u8 - 1) };
            let text = crate::win32::crt::path_out(ctx, memory, &text);
            let capacity = args[2] as usize;
            let copy = if text.len() + 1 <= capacity {
                text.to_vec()
            } else {
                Vec::new()
            };
            let _ = write_cstr(memory, args[1], &copy);
            ApiOutcome::cdecl(args[1])
        }
        "_splitpath" => split_path(ctx, memory, args),

        "??2@YAPAXI@Z" => {
            let address = ctx.shared.borrow_mut().heap.alloc(args[0]).unwrap_or(0);
            ApiOutcome::cdecl(address)
        }
        "??3@YAXPAX@Z" | "free" => {
            if args[0] != 0 {
                ctx.shared.borrow_mut().heap.free(args[0]);
            }
            ApiOutcome::cdecl(0)
        }

        // __CxxFrameHandler receives the function's FuncInfo in EAX.
        "__CxxFrameHandler" => {
            let funcinfo = memory.registers().map(|r| r.eax).unwrap_or(0);
            ApiOutcome::cdecl(cxx::cxx_frame_handler(
                ctx, memory, args[0], args[1], args[2], funcinfo,
            ))
        }
        "_except_handler3" => {
            ApiOutcome::cdecl(cxx::except_handler3(ctx, memory, args[0], args[1], args[2]))
        }
        "_XcptFilter" => ApiOutcome::cdecl(cxx::xcpt_filter(ctx, memory, args[0], u64::from(args[1]))),
        "_CxxThrowException" => cxx::throw(ctx, memory, args[0], args[1]),
        _ => return crate::win32::crt::dispatch(ctx, memory, name, args),
    };
    Some(outcome)
}
