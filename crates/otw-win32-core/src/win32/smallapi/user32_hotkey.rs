//! USER32's RegisterHotKey and UnregisterHotKey (#2438): the calling
//! thread's hot keys in the session's table (`win32::hotkey`, where what
//! Windows answered is told).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{hotkey, ApiContext, GuestMemory};

use super::set_error;

/// RegisterHotKey(window, id, modifiers, key) or UnregisterHotKey(window,
/// id), by `name`: TRUE, or FALSE with the last error set.
pub fn hot_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let thread = memory.current_thread();
    let pid = ctx.shared.borrow().pid;
    let (hwnd, id) = (args[0], args[1] as i32);
    let window = hotkey::whose(ctx, thread, hwnd);
    let done = match name {
        "RegisterHotKey" => hotkey::register(pid, thread, hwnd, window, id, args[2], args[3]),
        _ => hotkey::unregister(pid, thread, hwnd, window, id),
    };
    match done {
        Ok(()) => 1,
        Err(code) => {
            set_error(ctx, code);
            0
        }
    }
}
