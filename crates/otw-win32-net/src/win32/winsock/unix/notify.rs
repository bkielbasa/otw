//! WSAEventSelect, WSAAsyncSelect and WSAEnumNetworkEvents of an AF_UNIX
//! socket (#2175), as `afunix2175.c`'s `events-*` lines saw them (Windows
//! Server 2025 and 2022, x86 and x64 alike), the way `events` has them
//! for a TCP socket:
//!
//! - A listener records FD_ACCEPT for a connection waiting, once until
//!   accept re-enables it (none waiting after: nothing).
//! - A client selected before its connect: the connect fails with
//!   WSAEWOULDBLOCK (the selection made it non-blocking), FD_CONNECT and
//!   FD_WRITE are recorded together, both with 0; a connect to a path
//!   nobody listens on fails with WSAECONNREFUSED itself and records
//!   FD_CONNECT with WSAECONNREFUSED.
//! - A connected socket selected records FD_WRITE at once; data records
//!   FD_READ, not again until a receive re-enables it, then again while
//!   data is left; a peer that shuts its sending side or closes records
//!   FD_CLOSE (0) once.
//!
//! The selected sockets are looked at after each of their calls and in
//! the leaf's poll (a peer in another process sends meanwhile).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The events WSANETWORKEVENTS' iErrorCode covers.
const EVENTS: usize = 10;
/// The order they are told in.
const ORDER: [u16; 6] = [FD_CONNECT, FD_READ, FD_WRITE, super::super::events::FD_OOB, FD_ACCEPT, FD_CLOSE];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Notify {
    Event(u32),
    Message { window: u32, message: u32 },
}

/// A socket's selection and what it recorded.
#[derive(Clone, Debug)]
pub(in super::super) struct Selection {
    notify: Option<Notify>,
    events: u32,
    /// The events that may be recorded (each until its call re-enables it).
    armed: u32,
    recorded: u32,
    errors: [u32; EVENTS],
    /// What was there when last looked at.
    bytes: usize,
    pending: usize,
    /// FD_CLOSE was recorded (once).
    closed: bool,
    /// A connect ended (its error): FD_CONNECT, and FD_WRITE for one made.
    pub(super) connected: Option<u32>,
}

impl Selection {
    fn selected(&self) -> bool {
        self.notify.is_some() && self.events != 0
    }
}

fn bit(event: u16) -> usize {
    event.trailing_zeros() as usize
}

/// Whether `socket` is selected with events.
pub(super) fn selected(socket: &Socket) -> bool {
    socket.selection.as_ref().is_some_and(Selection::selected)
}

/// Look at `handle` and record what is due: what to tell.
fn check(shared: &mut SharedState, handle: u32) -> Vec<(Notify, u32, u32)> {
    let Some(socket) = shared.ext.find_mut::<Sockets>().and_then(|s| s.sockets.get_mut(&handle)) else { return Vec::new() };
    let look = socket.look();
    let listener = matches!(socket.state, State::Listening(_));
    // (A connect that failed is no close: `events-client-missing` 0x10.)
    let stream = matches!(socket.state, State::Connected { .. });
    let Some(sel) = socket.selection.as_mut().filter(|sel| sel.selected()) else { return Vec::new() };
    let events_mode = matches!(sel.notify, Some(Notify::Event(_)));
    let connected = sel.connected.take();
    let mut due = 0u32;
    for event in ORDER {
        let e = u32::from(event);
        if sel.events & e == 0 {
            continue;
        }
        let level = match event {
            FD_READ => look.bytes > 0 && !listener,
            FD_ACCEPT => look.pending > 0,
            FD_WRITE => look.write,
            FD_CLOSE => look.hup && stream,
            _ => false,
        };
        let arrived = match event {
            FD_READ => look.bytes > sel.bytes && !listener,
            FD_ACCEPT => look.pending > sel.pending,
            _ => false,
        };
        let now = match event {
            FD_CLOSE => level && !sel.closed,
            FD_CONNECT => connected.is_some(),
            FD_WRITE => connected == Some(0) || (level && sel.armed & e != 0 && connected.is_none()),
            _ => (level && sel.armed & e != 0) || (events_mode && arrived),
        };
        if now {
            due |= e;
        }
    }
    sel.bytes = look.bytes;
    sel.pending = look.pending;
    if due == 0 {
        return Vec::new();
    }
    sel.armed &= !due;
    if due & u32::from(FD_CLOSE) != 0 {
        sel.closed = true;
    }
    let notify = sel.notify.expect("selected");
    let mut told = Vec::new();
    for event in ORDER {
        if due & u32::from(event) == 0 {
            continue;
        }
        let error = match event {
            FD_CONNECT => connected.unwrap_or(0),
            // (A reset as a TCP socket's: `events`.)
            FD_CLOSE if look.error => conn::WSAECONNABORTED,
            _ => 0,
        };
        sel.recorded |= u32::from(event);
        sel.errors[bit(event)] = error;
        if !events_mode || told.is_empty() {
            told.push((notify, u32::from(event), error));
        }
    }
    if !events_mode {
        sel.recorded = 0;
    }
    told
}

/// Look at `handle` now and tell the program what came.
pub(super) fn check_now(ctx: &ApiContext, handle: u32) {
    let told = check(&mut ctx.shared.borrow_mut(), handle);
    for (notify, event, error) in told {
        match notify {
            Notify::Event(event) => crate::win32::sync::signal(ctx, event),
            Notify::Message { window, message } => crate::win32::user::post(ctx, window, message, handle, event | (error << 16)),
        }
    }
}

/// WSAEventSelect(s, event, events) and WSAAsyncSelect(s, window,
/// message, events): the selection replaced, the socket non-blocking, what
/// holds now recorded.
pub(super) fn select(ctx: &ApiContext, handle: u32, notify: Option<Notify>, events: u32) -> Result<u32, u32> {
    {
        let mut shared = ctx.shared.borrow_mut();
        let socket = socket_mut(&mut shared, handle)?;
        socket.nonblocking = true;
        let look = socket.look();
        socket.selection = Some(Selection {
            notify,
            events: if notify.is_some() { events & 0x3ff } else { 0 },
            armed: u32::MAX,
            recorded: 0,
            errors: [0; EVENTS],
            bytes: look.bytes,
            pending: look.pending,
            closed: false,
            connected: None,
        });
        // (What its peer does from now wakes the process: `conn::wake`.)
        socket.watch();
    }
    check_now(ctx, handle);
    Ok(0)
}

/// WSAEnumNetworkEvents(s, event, &WSANETWORKEVENTS): the events recorded
/// and their errors (the others' left as they were), the record cleared,
/// `event` unset.
pub(super) fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, event: u32, out: u64) -> Result<u32, u32> {
    socket_mut(&mut ctx.shared.borrow_mut(), handle)?;
    if out == 0 {
        return Err(WSAEINVAL);
    }
    check_now(ctx, handle);
    let mut shared = ctx.shared.borrow_mut();
    let (recorded, errors) = match socket_mut(&mut shared, handle)?.selection.as_mut() {
        Some(sel) => (std::mem::take(&mut sel.recorded), sel.errors),
        None => (0, [0; EVENTS]),
    };
    memory.write_u32_at(out, recorded).ok_or(WSAEFAULT)?;
    for (at, error) in errors.iter().enumerate() {
        if recorded & (1 << at) != 0 {
            let _ = memory.write_u32_at(out + 4 + 4 * at as u64, *error);
        }
    }
    if event != 0 {
        crate::win32::sync::reset_event(&mut shared.sync, event);
    }
    Ok(0)
}

/// A call of `handle` ended (`result`): the event it re-enables, an
/// accepted socket selected as its listener is, then a look.
pub(super) fn after_call(ctx: &ApiContext, name: &str, handle: u32, result: &Result<u32, u32>) {
    let accepted = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(sockets) = shared.ext.find_mut::<Sockets>() else { return };
        let Some(sel) = sockets.sockets.get_mut(&handle).and_then(|s| s.selection.as_mut()) else { return };
        let rearm = match name {
            "recv" | "recvfrom" | "WSARecv" | "WSARecvEx" => u32::from(FD_READ),
            "send" | "sendto" | "WSASend" if *result == Err(WSAEWOULDBLOCK) => u32::from(FD_WRITE),
            "accept" | "WSAAccept" => u32::from(FD_ACCEPT),
            _ => 0,
        };
        sel.armed |= rearm;
        let inherited = sel.clone();
        match (name, result) {
            ("accept" | "WSAAccept", Ok(accepted)) => {
                if let Some(socket) = sockets.sockets.get_mut(accepted) {
                    socket.nonblocking = true;
                    let look = socket.look();
                    socket.selection = Some(Selection { armed: u32::MAX, recorded: 0, errors: [0; EVENTS], bytes: look.bytes, pending: 0, closed: false, connected: None, ..inherited });
                    socket.watch();
                }
                Some(*accepted)
            }
            _ => None,
        }
    };
    check_now(ctx, handle);
    if let Some(accepted) = accepted {
        check_now(ctx, accepted);
    }
}

/// The leaf's poll: the selected sockets looked at. (A peer's acts wake
/// the process for it, `conn::wake`: its waits do not come back on a
/// timer for a selection, #2199.)
pub(super) fn poll(ctx: &ApiContext) {
    let handles: Vec<u32> = match ctx.shared.borrow().ext.find::<Sockets>() {
        Some(sockets) => sockets.sockets.iter().filter(|(_, s)| selected(s)).map(|(&h, _)| h).collect(),
        None => return,
    };
    for handle in handles {
        check_now(ctx, handle);
    }
}
