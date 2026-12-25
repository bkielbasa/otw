//! Start-up and shutdown: GdiplusStartup's input versions and tokens, the
//! notification hooks it hands a program that runs no background thread
//! (#1849), GDI+'s memory and its halftone palette.
//!
//! As Windows does (scripts/windows-oracle/notes/gdip1849.md): a NULL
//! token or input, or SuppressBackgroundThread with a NULL output, is
//! InvalidParameter before the version is looked at; a version other than
//! 1, 2 or 3 is UnsupportedGdiplusVersion; both leave the token and the
//! output as they were. Without SuppressBackgroundThread the output is not
//! written; with it, it gets two functions of their own (not the exports
//! GdiplusNotificationHook and GdiplusNotificationUnhook). Every start-up
//! gets a token of its own and every hook taken a token of its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// GdiplusStartupOutput's NotificationHook and NotificationUnhook: thunks
/// of gdiplus.dll of these names (Windows hands out functions that are not
/// its exports).
pub const HOOK: &str = "OTW_NotificationHook";
pub const UNHOOK: &str = "OTW_NotificationUnhook";

/// GpStatus UnsupportedGdiplusVersion.
pub const UNSUPPORTED_VERSION: u32 = 17;

/// The start-ups not shut down yet (their tokens, and whether each asked
/// for no background thread) and the hooks taken.
#[derive(Debug, Default)]
pub struct Session {
    starts: Vec<(u64, bool)>,
    hooks: Vec<u64>,
    last: u64,
}

impl Session {
    fn quiet(&self) -> bool {
        self.starts.iter().any(|&(_, suppressed)| suppressed)
    }

    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }
}

fn session<R>(ctx: &ApiContext, f: impl FnOnce(&mut Session) -> R) -> R {
    f(&mut ctx.shared.borrow_mut().ext.get_mut::<State>().session)
}

pub fn startup(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    Some(match name {
        "GdiplusStartup" => start(ctx, memory, a.p(0), a.p(1), a.p(2)),
        // A token not handed out, or shut down already, changes nothing.
        "GdiplusShutdown" => {
            session(ctx, |s| {
                s.starts.retain(|&(token, _)| token != a.p(0));
                if !s.quiet() {
                    s.hooks.clear();
                }
            });
            OK
        }
        "GdiplusNotificationHook" | HOOK => hook(ctx, memory, a.p(0)),
        // Returns nothing; a token not handed out is no error.
        "GdiplusNotificationUnhook" | UNHOOK => {
            session(ctx, |s| s.hooks.retain(|&token| token != a.p(0)));
            OK
        }
        // GDI's halftone palette; Windows Forms asks for it when it paints
        // (Graphics.GetHalftonePalette).
        "GdipCreateHalftonePalette" => {
            gdi::dispatch(ctx, memory, &crate::kernel::pe::ImportName::ByName("CreateHalftonePalette".into()), &[0])
                .map_or(0, |outcome| outcome.value)
        }
        "GdipAlloc" => ctx.shared.borrow_mut().heap.alloc(a.u(0).max(1)).unwrap_or(0),
        // GdipAlloc's blocks are below 4 GiB: a pointer above is none of
        // them, though its low half may be one, which stays (OTW's choice:
        // Windows documents only GdipAlloc's, #2028).
        "GdipFree" => {
            if let Some(block) = u32::try_from(a.p(0)).ok().filter(|&b| b != 0) {
                ctx.shared.borrow_mut().heap.free(block);
            }
            OK
        }
        _ => return None,
    })
}

/// GdiplusStartup(&token, input, &output). The input is
/// GdiplusStartupInput (version 1) or GdiplusStartupInputEx (2 and 3):
/// the version, DebugEventCallback, SuppressBackgroundThread at two
/// pointers in, then SuppressExternalCodecs (and StartupParameters).
fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, token: u64, input: u64, output: u64) -> u32 {
    let size = u64::from(memory.ptr_size());
    let suppress = input != 0 && read_dword(memory, input + 2 * size).unwrap_or(0) != 0;
    if token == 0 || input == 0 || (suppress && output == 0) {
        return INVALID_PARAMETER;
    }
    // Version 3 is refused by Server 2022's GDI+ and taken by Server
    // 2025's; OTW takes it.
    if !(1..=3).contains(&read_dword(memory, input).unwrap_or(0)) {
        return UNSUPPORTED_VERSION;
    }
    let value = session(ctx, |s| {
        let value = s.next();
        s.starts.push((value, suppress));
        value
    });
    write_pointer(memory, token, value);
    if suppress {
        let thunk = |name: &str| u64::from(crate::win32::kernel32::import_thunk(ctx, "gdiplus.dll", name).unwrap_or(0));
        let (hook, unhook) = (thunk(HOOK), thunk(UNHOOK));
        write_pointer(memory, output, hook);
        write_pointer(memory, output + size, unhook);
    }
    OK
}

/// NotificationHook(&token): Ok and a new token while a start-up without
/// a background thread is running, else GenericError with the token not
/// written (the export called by a program that has the thread). A NULL
/// token faults on Windows; here it is InvalidParameter.
fn hook(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64) -> u32 {
    if out == 0 {
        return INVALID_PARAMETER;
    }
    let taken = session(ctx, |s| {
        s.quiet().then(|| {
            let token = s.next();
            s.hooks.push(token);
            token
        })
    });
    match taken {
        Some(token) => {
            write_pointer(memory, out, token);
            OK
        }
        None => GENERIC_ERROR,
    }
}

#[cfg(test)]
mod tests;
