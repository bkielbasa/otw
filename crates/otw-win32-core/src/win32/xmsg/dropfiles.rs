//! WM_DROPFILES posted to a window of another process (#1565): its HDROP
//! goes along, as measured on Windows (xmsg1537.c round 1565, run
//! 51291369301, `testdata/xmsg1565-windows.txt`). The window gets a handle
//! of its own, a GMEM_MOVEABLE block (from a fixed one too) holding every
//! byte of the sender's (its GlobalSize: the DROPFILES header, what lies
//! between it and the list, the list and whatever follows it), which
//! DragQueryFile reads and DragFinish frees; the sender's block is freed
//! by the post itself (GlobalFree after it fails), PostMessageA or W
//! alike. A wParam that is no block, 0 too, is refused with
//! ERROR_INVALID_HANDLE. The block's layout is the same in 32- and 64-bit
//! processes, so it goes as it is between them. Sent (SendMessage,
//! SendNotifyMessage) the HDROP passes as it is (#1537); within one
//! process nothing changes.
//!
//! The receiving process takes the message in (`xmsg::take`) where it has
//! no memory to write: the block is made when its thread next looks at
//! its queue ([`materialize`], from `fetch_message`), before it can see
//! the message.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Kind, Message};
use crate::kernel::memory::GuestMemory;
use crate::win32::clipboard::WM_DROPFILES;
use crate::win32::{kobj, ApiContext, SharedState};

const GMEM_MOVEABLE: u32 = 0x2;

/// Where the blocks to be made stand in the queue until then: a value no
/// handle has (the low half a counter).
const TOKEN: u32 = 0xD7F0_0000;

/// The posted drops of this process whose block is still to be made.
#[derive(Default)]
pub struct Pending {
    next: u32,
    blocks: Vec<(u32, Vec<u8>)>,
}

/// ERROR_INVALID_HANDLE: PostMessage's refusal of a WM_DROPFILES whose
/// wParam is no block (0 too).
pub const ERROR_INVALID_HANDLE: u32 = 6;

/// The sender's side of PostMessage(WM_DROPFILES) to a window of process
/// `target`: its block's bytes, to go with the message, the block freed
/// (a fixed one too); refused (ERROR_INVALID_HANDLE, nothing posted) when
/// wParam is no block. None, the value going as it is, for anything else:
/// another message, PostThreadMessage, a broadcast, and SendNotifyMessage
/// (measured: the window gets the sender's handle, which stays the
/// sender's).
pub fn carried(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: Option<u32>, kind: Kind, args: [u32; 4]) -> Result<Option<Vec<u8>>, u32> {
    let [hwnd, message, wparam, _] = args;
    if message != WM_DROPFILES || kind != Kind::Posted || hwnd == 0 || !target.is_some_and(|pid| kobj::with(|k| k.running(pid))) {
        return Ok(None);
    }
    let bytes = crate::win32::clipboard::global_bytes(ctx, memory, wparam).ok_or(ERROR_INVALID_HANDLE)?;
    ctx.shared.borrow().heap.global_free(wparam);
    Ok(Some(bytes))
}

/// The receiver's side, as the message arrives: its block noted, to be
/// made, the message holding its token meanwhile.
pub fn arrived(shared: &mut SharedState, message: &mut Message) {
    if message.message != WM_DROPFILES || message.kind != Kind::Posted || message.hwnd == 0 {
        return;
    }
    let Some(bytes) = message.data.take() else { return };
    let pending = shared.ext.get_mut::<Pending>();
    let token = TOKEN | (pending.next & 0xFFFF);
    pending.next = pending.next.wrapping_add(1);
    pending.blocks.push((token, bytes));
    message.wparam = token;
    message.high.0 = 0;
}

/// Make the blocks of the drops that arrived: each message holding a
/// token gets a block of its own (one per window a broadcast reached); a
/// message gone meanwhile (its window destroyed) leaves none.
pub fn materialize(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let blocks = {
        let mut shared = ctx.shared.borrow_mut();
        let pending = shared.ext.get_mut::<Pending>();
        if pending.blocks.is_empty() {
            return;
        }
        std::mem::take(&mut pending.blocks)
    };
    for (token, bytes) in blocks {
        loop {
            let at = ctx.shared.borrow().gui.posted.iter().position(|m| m.message == WM_DROPFILES && m.wparam == token);
            let Some(at) = at else { break };
            let handle = block(ctx, memory, &bytes);
            if let Some(m) = ctx.shared.borrow_mut().gui.posted.get_mut(at) {
                m.wparam = handle;
            }
        }
    }
}

/// A GMEM_MOVEABLE block holding `bytes`, as GlobalAlloc makes one (0 if
/// there is no room).
fn block(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let handle = crate::win32::kernel32::global_alloc(ctx, memory, true, GMEM_MOVEABLE, bytes.len() as u32);
    let data = ctx.shared.borrow().heap.global_data(handle);
    if let Some((data, _)) = data {
        let _ = memory.write_bytes(data, bytes);
    }
    handle
}

#[cfg(test)]
#[path = "dropfiles_tests.rs"]
mod tests;
